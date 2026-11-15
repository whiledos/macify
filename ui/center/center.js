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
const svg = (tag, attrs = {}) => {
  const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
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

// ---- date tile and the analog clock ---------------------------------------------------------------------
function tick() {
  const now = new Date();
  $("dow").textContent = now.toLocaleDateString(undefined, { weekday: "long" });
  $("dnum").textContent = String(now.getDate());
  $("dmon").textContent = now.toLocaleDateString(undefined, { month: "long", year: "numeric" });
  const s = now.getSeconds(), m = now.getMinutes() + s / 60, hr = (now.getHours() % 12) + m / 60;
  $("hh").style.transform = `rotate(${hr * 30}deg)`;
  $("mh").style.transform = `rotate(${m * 6}deg)`;
  $("sh").style.transform = `rotate(${s * 6}deg)`;
}

function face() {
  const ticks = $("ticks");
  for (let i = 0; i < 60; i++) {
    const big = i % 5 === 0, a = (i * 6 * Math.PI) / 180, r1 = big ? 40 : 44, r2 = 47;
    ticks.append(svg("line", { class: big ? "tick big" : "tick", x1: 50 + r1 * Math.sin(a), y1: 50 - r1 * Math.cos(a), x2: 50 + r2 * Math.sin(a), y2: 50 - r2 * Math.cos(a) }));
  }
}

// ---- month ------------------------------------------------------------------------------------------------
function calendar() {
  const first = new Date(shown.getFullYear(), shown.getMonth(), 1);
  $("month").textContent = first.toLocaleDateString(undefined, { month: "long", year: "numeric" });
  const grid = $("grid");
  grid.replaceChildren();
  const start = (first.getDay() + 6) % 7; // Monday first
  for (let i = 0; i < 7; i++) grid.append(h("div", { className: "dw", textContent: new Date(2024, 0, 1 + i).toLocaleDateString(undefined, { weekday: "narrow" }) }));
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
  if (s < 3600) return `${Math.floor(s / 60)} ${t("min")}`;
  if (s < 86400) return `${Math.floor(s / 3600)} ${t("h")}`;
  return new Date(seconds * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

function card(entry) {
  const ic = h("div", { className: "ic", textContent: "🔔" });
  if (entry.app) {
    invoke("finder_icon", { path: entry.app, size: 96, kind: "icon" }).then((url) => {
      if (url) ic.replaceChildren(h("img", { src: url, alt: "" }));
    }).catch(() => {});
  }
  const el = h("div", { className: "card", role: "article" }, ic,
    h("div", { className: "tx" },
      h("div", { className: "meta" }, h("span", { className: "app", textContent: entry.appName }), h("span", { className: "when", textContent: ago(entry.time) })),
      h("div", { className: "ti", textContent: entry.title }),
      entry.body ? h("div", { className: "bd", textContent: entry.body }) : null));
  el.dataset.glass = "";
  el.dataset.frost = "0.3";
  el.dataset.adapt = "0.12";
  return el;
}

async function history() {
  let list = [];
  try { list = (await invoke("center_history")) || []; } catch (_) {}
  const key = JSON.stringify(list.map((e) => [e.time, e.title, e.body]));
  if (key === seen) return;
  seen = key;
  const box = $("list");
  // cards that were not there before slide in (not on the first fill, which the entrance animates)
  const before = new Set([...box.querySelectorAll(".card")].map((el) => el.dataset.key));
  const first = before.size === 0 && !box.querySelector(".none");
  if (list.length) {
    box.replaceChildren(...list.map((entry) => {
      const el = card(entry);
      el.dataset.key = JSON.stringify([entry.time, entry.title]);
      if (!first && !before.has(el.dataset.key)) el.classList.add("fresh");
      return el;
    }));
  }
  else {
    const none = h("div", { className: "none", textContent: t("No notifications") });
    none.dataset.glass = "";
    none.dataset.frost = "0.3";
    none.dataset.adapt = "0.12";
    box.replaceChildren(none);
  }
  $("clear").hidden = !list.length;
  kit.glass.follow(500);
}

// ---- entrance and exit ------------------------------------------------------------------------------------------
let entered = 0;
function enter() {
  const root = $("root");
  root.classList.remove("leaving", "entering");
  const tiles = [...root.querySelectorAll(".sec-head, .card, .none, .w")];
  tiles.forEach((el, i) => el.style.setProperty("--i", String(i)));
  void root.offsetWidth; // restart the animations
  root.classList.add("entering");
  // once everything is in, the class goes: a card made later (a new notification) must not replay the entrance
  const done = 420 + tiles.length * 28 + 40;
  clearTimeout(entered);
  entered = setTimeout(() => root.classList.remove("entering"), done);
  kit.glass.follow(done);
}

function leave() {
  $("root").classList.remove("entering");
  $("root").classList.add("leaving");
  kit.glass.follow(260);
}

// ---- start ------------------------------------------------------------------------------------------------
let saveTimer = 0;
async function start() {
  settings = await invoke("settings_get");
  applyTheme();
  setLanguage(settings.general.language);
  $("nt").textContent = t("Notifications");
  $("wt").textContent = t("Widgets");
  $("nb").textContent = t("Notes");
  $("clear").textContent = t("Clear");
  $("notes").placeholder = t("Write something…");
  face();
  tick();
  setInterval(tick, 1000);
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
  document.body.addEventListener("pointerdown", (e) => { if (!e.target.closest(".w, .card, .none, .sec-head")) invoke("center_hide"); });
  await history();
  setInterval(history, 1200);
  kit.glass.attach(invoke);
  // the glass follows the tiles while the list scrolls (it only caught up once a second before)
  $("scroll").addEventListener("scroll", () => kit.glass.sync(), { passive: true });
  enter();
  listen("center:show", async () => {
    shown = new Date();
    calendar();
    tick();
    seen = "";
    await history();
    $("scroll").scrollTop = 0;
    enter();
  });
  listen("center:leave", leave);
  listen("settings:all", (event) => { settings = event.payload; applyTheme(); });
}

start().catch((error) => { document.body.textContent = `Notification Center failed to start: ${error}`; });
