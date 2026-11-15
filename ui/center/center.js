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

let settings = null;
let shown = new Date(); // the month in the calendar
let seen = "";

// ---- theme --------------------------------------------------------------------------------------------
const dark = window.matchMedia("(prefers-color-scheme: dark)");
function applyTheme() {
  const m = settings.appearance.mode;
  document.documentElement.dataset.theme = m === "dark" || (m === "auto" && dark.matches) ? "dark" : "light";
  document.documentElement.style.setProperty("--accent", settings.appearance.accentColor);
  document.documentElement.toggleAttribute("data-reduce-motion", !!settings.dock.reducedMotion);
}

// ---- date, clock, calendar ----------------------------------------------------------------------------
const locale = () => undefined; // the system's
function tick() {
  const now = new Date();
  $("date").textContent = now.toLocaleDateString(locale(), { weekday: "long", month: "long", day: "numeric" });
  $("time").textContent = now.toLocaleTimeString(locale(), { hour: "numeric", minute: "2-digit" });
  $("weekday").textContent = now.toLocaleDateString(locale(), { weekday: "long" });
}

function calendar() {
  const first = new Date(shown.getFullYear(), shown.getMonth(), 1);
  $("month").textContent = first.toLocaleDateString(locale(), { month: "long", year: "numeric" });
  const grid = $("grid");
  grid.replaceChildren();
  const start = (first.getDay() + 6) % 7; // Monday first
  const weekdays = [...Array(7)].map((_, i) => new Date(2024, 0, 1 + i).toLocaleDateString(locale(), { weekday: "narrow" }));
  for (const w of weekdays) grid.append(h("div", { className: "dow", textContent: w }));
  const today = new Date();
  for (let i = 0; i < 42; i++) {
    const day = new Date(first.getFullYear(), first.getMonth(), 1 - start + i);
    if (i >= 35 && day.getMonth() !== first.getMonth()) break;
    const cls = ["day"];
    if (day.getMonth() !== first.getMonth()) cls.push("dim");
    if (day.toDateString() === today.toDateString()) cls.push("today");
    grid.append(h("div", { className: cls.join(" "), textContent: String(day.getDate()) }));
  }
  kit.glass.sync();
}

// ---- notifications --------------------------------------------------------------------------------------
function ago(seconds) {
  const s = Math.max(0, Math.floor(Date.now() / 1000) - seconds);
  if (s < 60) return t("now");
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  if (s < 86400) return `${Math.floor(s / 3600)} h`;
  return new Date(seconds * 1000).toLocaleDateString(locale(), { month: "short", day: "numeric" });
}

function card(entry) {
  const ic = h("div", { className: "ic", textContent: "🔔" });
  if (entry.app) {
    invoke("finder_icon", { path: entry.app, size: 64, kind: "icon" }).then((url) => {
      if (url) ic.replaceChildren(h("img", { src: url, alt: "" }));
    }).catch(() => {});
  }
  const el = h("div", { className: "card", role: "article" }, ic,
    h("div", { className: "tx" }, h("div", { className: "ti", textContent: entry.title }), entry.body ? h("div", { className: "bd", textContent: entry.body }) : null),
    h("div", { className: "when", textContent: ago(entry.time) }));
  el.dataset.glass = "";
  el.dataset.adapt = "0.5";
  return el;
}

async function history() {
  let list = [];
  try { list = (await invoke("center_history")) || []; } catch (_) {}
  const key = JSON.stringify(list.map((e) => [e.time, e.title, e.body]));
  if (key === seen) return;
  seen = key;
  const box = $("list");
  box.replaceChildren(...(list.length ? list.map(card) : [h("div", { className: "empty", textContent: t("No new notifications") })]));
  if (!list.length) box.firstChild.dataset.glass = "";
  kit.glass.follow(400);
}

// ---- start ------------------------------------------------------------------------------------------------
let saveTimer = 0;
async function start() {
  settings = await invoke("settings_get");
  applyTheme();
  setLanguage(settings.general.language);
  document.querySelector(".notes b").textContent = t("Notes");
  document.querySelector(".list-head b").textContent = t("Notifications");
  $("clear").textContent = t("Clear");
  $("notes").placeholder = t("Write something…");
  tick();
  setInterval(tick, 5000);
  calendar();
  $("prev").onclick = () => { shown = new Date(shown.getFullYear(), shown.getMonth() - 1, 1); calendar(); };
  $("next").onclick = () => { shown = new Date(shown.getFullYear(), shown.getMonth() + 1, 1); calendar(); };
  $("clear").onclick = async () => { await invoke("center_clear"); seen = ""; history(); };
  $("notes").value = (await invoke("center_notes_get")) || "";
  $("notes").addEventListener("input", () => {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => invoke("center_notes_set", { text: $("notes").value }), 400);
  });
  addEventListener("keydown", (e) => { if (e.key === "Escape") invoke("center_hide"); });
  // a click on the transparent part of the window closes it
  document.body.addEventListener("pointerdown", (e) => { if (!e.target.closest(".w, .card, .hd, .list-head, .empty")) invoke("center_hide"); });
  await history();
  setInterval(history, 1500);
  kit.glass.attach(invoke);
  listen("center:show", () => {
    shown = new Date();
    calendar();
    tick();
    seen = "";
    history();
    $("root").classList.remove("leaving");
    kit.glass.follow(500);
  });
  listen("center:leave", () => { $("root").classList.add("leaving"); kit.glass.follow(220); });
  listen("settings:all", (event) => { settings = event.payload; applyTheme(); });
}

start().catch((error) => { document.body.textContent = `Notification Center failed to start: ${error}`; });
