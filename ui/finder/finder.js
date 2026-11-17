// Finder window: state, navigation, selection, file operations, keyboard, drag and drop.
// The disk and the shell are reached through the `finder_*` commands (macify-files).
import * as kit from "../kit/kit.js";
import { liquidAll } from "../kit/liquid.js";
import { History } from "./history.js";
import { baseName, fmtDate, fmtSize, joinPath, plural, samePath, shownName, stemLength } from "./format.js";
import { attach, glyph, setInvoke } from "./icons.js";
import { closeMenu, menuOpen, showMenu } from "./menu.js";
import { QuickLook } from "./quicklook.js";
import { TAG_COLORS, parentOf, renderColumns, renderGallery, renderIcons, renderList } from "./views.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const win = window.__TAURI__.window.getCurrentWindow();
setInvoke(invoke);

const $ = (id) => document.getElementById(id);
const h = (tag, props = {}, ...kids) => {
  const el = Object.assign(document.createElement(tag), props);
  for (const kid of kids.flat()) if (kid != null) el.append(kid);
  return el;
};

const TRASH = "shell:RecycleBinFolder";
const VIEWS = [["icons", "Icons"], ["list", "List"], ["columns", "Columns"], ["gallery", "Gallery"]];
const SORTS = [["name", "Name"], ["kind", "Kind"], ["modified", "Date Modified"], ["created", "Date Created"], ["size", "Size"]];
const GROUPS = [["none", "None"], ["name", "Name"], ["kind", "Kind"], ["modified", "Date Modified"], ["created", "Date Created"], ["size", "Size"]];
const renderers = { list: renderList, icons: renderIcons, columns: renderColumns, gallery: renderGallery };

const S = {
  settings: null,
  places: { favorites: [], locations: [] },
  tags: [],
  tabs: [],
  at: 0,
  cut: new Set(),
  dragging: null,
  renaming: false,
  typed: "",
  typedAt: 0,
  galleryToken: 0,
  folded: new Set(),
  sideHidden: false,
  // kept between windows (localStorage, see `remember`): the preview pane, folders pinned to the sidebar,
  // recently visited folders, and the view each folder was last shown in
  previewOn: false,
  pins: [],
  recents: [],
  views: {},
  editingPath: false,
};
let seq = 0;

// ---- what this Finder remembers -----------------------------------------------------------------------
const STORE = "macify.finder.v1";
function recall() {
  try {
    const saved = JSON.parse(localStorage.getItem(STORE) || "{}");
    S.previewOn = !!saved.previewOn;
    S.sideHidden = !!saved.sideHidden;
    S.pins = Array.isArray(saved.pins) ? saved.pins.filter((p) => typeof p === "string") : [];
    S.recents = Array.isArray(saved.recents) ? saved.recents.filter((p) => typeof p === "string") : [];
    S.views = saved.views && typeof saved.views === "object" ? saved.views : {};
    S.folded = new Set(Array.isArray(saved.folded) ? saved.folded : []);
  } catch (_) { /* a private or broken store: start fresh */ }
}
function remember() {
  try {
    localStorage.setItem(STORE, JSON.stringify({ previewOn: S.previewOn, sideHidden: S.sideHidden, pins: S.pins, recents: S.recents, views: S.views, folded: [...S.folded] }));
  } catch (_) { /* not kept: fine */ }
}
const folderKey = (path) => (path || "").replace(/[\\/]+$/, "").toLowerCase();
function noteVisit(path) {
  if (!path || path.startsWith("shell:")) return;
  S.recents = [path, ...S.recents.filter((p) => folderKey(p) !== folderKey(path))].slice(0, 6);
  remember();
}
function noteView(t) {
  if (t.mode !== "folder" || !t.path) return;
  S.views[folderKey(t.path)] = t.view;
  const keys = Object.keys(S.views);
  if (keys.length > 400) for (const key of keys.slice(0, keys.length - 400)) delete S.views[key];
  remember();
}
const ql = new QuickLook(invoke);

const tab = () => S.tabs[S.at];
const app = {
  get tab() { return tab(); },
  rows: (t) => flatRows(t),
  isOpen: (t, path) => folderOpen(t, path),
  get settings() { return S.settings; },
  get cut() { return S.cut; },
  sortBy,
  fillGallery,
};

// ---- tabs and loading ---------------------------------------------------------------------------

function makeTab(path, view) {
  return {
    id: ++seq, history: new History(path), path, root: path, mode: "folder", tag: null, query: "",
    view: view || S.settings.finder.defaultView, sort: { key: "name", ascending: true }, group: "none",
    listing: null, error: null, selection: new Set(), anchor: null, focus: null, trail: [], cols: [], colPreview: null, scroll: 0, sig: "",
    open: new Set(), kids: new Map(),
  };
}

const arrangement = (t) => ({
  order: { key: t.sort.key, ascending: t.sort.ascending, foldersFirst: true },
  now: Math.floor(Date.now() / 1000),
  utcOffset: -new Date().getTimezoneOffset() * 60,
});

const emptyListing = () => ({ path: "", parent: null, crumbs: [], entries: [], groups: [], free: null });
const signature = (l) => `${l.entries.map((e) => `${e.path}|${e.size}|${e.modified}|${e.tags.join(",")}`).join("\n")}#${l.complete}`;

async function load(t, { silent = false } = {}) {
  let listing = null;
  const asked = { mode: t.mode, path: t.path, query: t.query, tag: t.tag };
  try {
    if (t.mode === "tag") {
      listing = await invoke("finder_tagged", { tag: t.tag, groupBy: t.group, ...arrangement(t) });
    } else if (t.mode === "search") {
      const result = await invoke("finder_search", { root: t.root, text: t.query, ...arrangement(t) });
      if (result.cancelled) return;
      listing = { ...emptyListing(), path: t.root, entries: result.entries, groups: result.groups, complete: result.complete };
    } else {
      listing = await invoke("finder_list", { path: t.path, groupBy: t.group, ...arrangement(t) });
    }
    t.error = null;
  } catch (error) {
    t.error = String(error);
  }
  // The tab went somewhere else while the answer was on its way.
  if (t.mode !== asked.mode || t.path !== asked.path || t.query !== asked.query || t.tag !== asked.tag) return;
  if (!listing) {
    // A folder that vanished (deleted, drive removed) sends the tab one level up.
    if (t.mode === "folder" && /cannot be found/.test(t.error || "") && t.path) {
      t.history.forget(t.path);
      const up = parentOf(t.path);
      if (up && up !== t.path) { t.path = up; t.error = null; return load(t, { silent }); }
    }
    listing = emptyListing();
  }
  // folders that were open are read again (their contents may have changed)
  if (t.mode === "folder" && t.view === "list" && t.open.size) await Promise.all([...t.open].map((k) => fetchKids(t, k)));
  const sig = `${signature(listing)}|${t.error}|${[...t.kids.values()].map((l) => l.map((e) => `${e.path}${e.modified}${e.size}`).join()).join("/")}`;
  const changed = sig !== t.sig;
  t.sig = sig;
  t.listing = listing;
  const here = new Set(listing.entries.map((e) => e.path));
  for (const path of [...t.selection]) if (!here.has(path) && t.view !== "columns") t.selection.delete(path);
  if (t.view === "columns") await rebuildColumns(t);
  if (t === tab() && (changed || !silent)) render();
}

// The columns follow the chain of selected items: root folder, selected folder, its selected folder, ...
async function rebuildColumns(t) {
  const columns = [{ path: t.path, entries: t.listing.entries, sel: null }];
  t.colPreview = null;
  for (let i = 0; i < t.trail.length; i++) {
    const entry = columns[i].entries.find((e) => e.path === t.trail[i]);
    if (!entry) { t.trail.length = i; break; }
    columns[i].sel = entry.path;
    if (!entry.isDir) { t.colPreview = entry; break; }
    const inner = await invoke("finder_list", { path: entry.path, groupBy: "none", ...arrangement(t) }).catch(() => null);
    columns.push({ path: entry.path, entries: inner?.entries ?? [], sel: null });
  }
  t.cols = columns;
}

// ---- navigation -----------------------------------------------------------------------------------

async function go(path, { record = true } = {}) {
  const t = tab();
  closeQuickLook();
  if (record) t.history.visit(path);
  t.fresh = true;
  Object.assign(t, { path, root: path, mode: "folder", tag: null, query: "", trail: [], colPreview: null, scroll: 0, focus: null, anchor: null, open: new Set(), kids: new Map() });
  // a folder opens in the view it was last seen in
  const known = S.views[folderKey(path)];
  if (known && renderers[known]) t.view = known;
  t.selection = new Set();
  $("search").value = "";
  noteVisit(path);
  await load(t);
}

const back = async () => { const p = tab().history.back(); if (p != null) await go(p, { record: false }); };
const forward = async () => { const p = tab().history.forward(); if (p != null) await go(p, { record: false }); };
const up = async () => {
  const t = tab();
  if (t.mode === "folder" && t.listing?.parent != null) await go(t.listing.parent);
  else if (t.mode !== "folder") await go(t.path);
};

function open(entry) {
  if (entry.isDir) go(entry.path);
  else invoke("finder_open", { path: entry.path }).catch(toast);
}

async function openTag(id) {
  const t = tab();
  t.fresh = true;
  Object.assign(t, { mode: "tag", tag: id, query: "", trail: [], colPreview: null, scroll: 0 });
  t.selection = new Set();
  $("search").value = "";
  await load(t);
}

function sortBy(key) {
  const t = tab();
  t.sort = { key, ascending: t.sort.key === key ? !t.sort.ascending : true };
  load(t);
}

// ---- selection ------------------------------------------------------------------------------------

const lookup = (t) => {
  const all = new Map();
  for (const e of t.listing?.entries ?? []) all.set(e.path.toLowerCase(), e);
  for (const column of t.cols) for (const e of column.entries) all.set(e.path.toLowerCase(), e);
  if (t.colPreview) all.set(t.colPreview.path.toLowerCase(), t.colPreview);
  for (const list of t.kids.values()) for (const e of list) all.set(e.path.toLowerCase(), e);
  return all;
};

// ---- folders opened in place (the disclosure triangles of the List view) -----------------------------

const keyOf = (path) => path.toLowerCase();
const folderOpen = (t, path) => t.open.has(keyOf(path));
const kidsOf = (t, path) => t.kids.get(keyOf(path)) ?? [];

// The rows the list shows, top to bottom, with their depth.
function flatRows(t) {
  const rows = [];
  const walk = (entries, depth) => {
    for (const entry of entries) {
      rows.push({ entry, depth });
      if (entry.isDir && folderOpen(t, entry.path)) walk(kidsOf(t, entry.path), depth + 1);
    }
  };
  walk(t.listing?.entries ?? [], 0);
  return rows;
}
const orderOf = (t) => (t.view === "list" && t.mode === "folder" ? flatRows(t).map((r) => r.entry) : t.listing?.entries ?? []);

async function fetchKids(t, path) {
  const inner = await invoke("finder_list", { path, groupBy: "none", ...arrangement(t) }).catch(() => null);
  if (inner) t.kids.set(keyOf(path), inner.entries); else { t.open.delete(keyOf(path)); t.kids.delete(keyOf(path)); }
}

async function toggleFolder(path, force) {
  const t = tab();
  const open = force ?? !folderOpen(t, path);
  if (open) { t.open.add(keyOf(path)); await fetchKids(t, path); } else {
    // closing also closes what was open inside
    for (const k of [...t.open]) if (k === keyOf(path) || k.startsWith(`${keyOf(path)}\\`)) t.open.delete(k);
    for (const k of [...t.kids.keys()]) if (k.startsWith(`${keyOf(path)}\\`)) t.kids.delete(k);
    for (const p of [...t.selection]) if (keyOf(p).startsWith(`${keyOf(path)}\\`)) t.selection.delete(p);
  }
  render();
}
const find = (path) => lookup(tab()).get(path.toLowerCase());
const selected = () => [...tab().selection].map(find).filter(Boolean);
const selectedPaths = () => selected().map((e) => e.path);
const focused = () => (tab().focus ? find(tab().focus) : null) || selected().at(-1) || null;

function select(path, { extend = false, toggle = false } = {}) {
  const t = tab();
  const order = orderOf(t).map((e) => e.path);
  if (extend && t.anchor && order.includes(path)) {
    const a = order.indexOf(t.anchor), b = order.indexOf(path);
    t.selection = new Set(order.slice(Math.min(a, b), Math.max(a, b) + 1));
  } else if (toggle) {
    if (t.selection.has(path)) t.selection.delete(path); else t.selection.add(path);
    t.anchor = path;
  } else {
    t.selection = new Set([path]);
    t.anchor = path;
  }
  t.focus = path;
  selectionChanged();
}

function selectionChanged() {
  const t = tab();
  if (t.view === "gallery" || t.view === "columns") { render(); }
  else {
    for (const el of $("stage").querySelectorAll(".item")) el.classList.toggle("sel", t.selection.has(el.dataset.path));
    renderFooter(t);
    renderToolbar(t);
    renderPreview(t);
  }
  const entry = focused();
  if (ql.isOpen && entry) ql.show(entry);
}

function clearSelection() {
  const t = tab();
  if (!t.selection.size) return;
  t.selection = new Set();
  t.trail = [];
  selectionChanged();
}

function selectAll() {
  const t = tab();
  t.selection = new Set(orderOf(t).map((e) => e.path));
  t.focus = [...t.selection].at(-1) ?? null;
  selectionChanged();
}

function tilesPerRow() {
  const tiles = [...$("stage").querySelectorAll(".tile")];
  if (tiles.length < 2) return 1;
  const top = tiles[0].offsetTop;
  const n = tiles.findIndex((el) => el.offsetTop !== top);
  return n < 0 ? tiles.length : n;
}

function reveal(path) {
  $("stage").querySelector(`.item[data-path="${CSS.escape(path)}"]`)?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

// Arrow keys.
async function arrow(key, extend) {
  const t = tab();
  if (t.view === "columns") return columnsArrow(key);
  const entries = orderOf(t);
  if (!entries.length) return;
  if (t.view === "list" && (key === "ArrowLeft" || key === "ArrowRight")) return listHorizontal(key, entries);
  const step = { ArrowUp: t.view === "icons" ? -tilesPerRow() : -1, ArrowDown: t.view === "icons" ? tilesPerRow() : 1, ArrowLeft: t.view === "list" ? 0 : -1, ArrowRight: t.view === "list" ? 0 : 1 }[key];
  if (!step) return;
  const at = t.focus ? entries.findIndex((e) => e.path === t.focus) : -1;
  const next = at < 0 ? (step > 0 ? 0 : entries.length - 1) : Math.max(0, Math.min(entries.length - 1, at + step));
  select(entries[next].path, { extend });
  reveal(entries[next].path);
}

// Right opens the folder under the cursor (or steps into it), Left closes it (or goes to its parent).
async function listHorizontal(key, entries) {
  const t = tab();
  const here = entries.find((e) => e.path === t.focus);
  if (!here) return;
  if (key === "ArrowRight" && here.isDir) {
    if (!folderOpen(t, here.path)) return toggleFolder(here.path, true);
    const first = kidsOf(t, here.path)[0];
    if (first) { select(first.path); reveal(first.path); }
  } else if (key === "ArrowLeft") {
    if (here.isDir && folderOpen(t, here.path)) return toggleFolder(here.path, false);
    const parent = entries.find((e) => e.isDir && folderOpen(t, e.path) && kidsOf(t, e.path).some((k) => k.path === here.path));
    if (parent) { select(parent.path); reveal(parent.path); }
  }
}

async function columnsArrow(key) {
  const t = tab();
  if (key === "ArrowLeft") {
    if (t.trail.length) { t.trail.pop(); t.selection = new Set(t.trail.length ? [t.trail.at(-1)] : []); t.focus = t.trail.at(-1) ?? null; await rebuildColumns(t); render(); }
    return;
  }
  if (key === "ArrowRight") {
    const entry = t.trail.length ? find(t.trail.at(-1)) : null;
    if (entry?.isDir) {
      const inner = t.cols[t.trail.length];
      if (inner?.entries.length) await colClick(t.trail.length, inner.entries[0]);
    }
    return;
  }
  const index = t.trail.length ? t.trail.length - 1 : 0;
  const entries = t.cols[index]?.entries ?? [];
  if (!entries.length) return;
  const at = entries.findIndex((e) => e.path === (t.trail[index] ?? ""));
  const next = at < 0 ? 0 : Math.max(0, Math.min(entries.length - 1, at + (key === "ArrowDown" ? 1 : -1)));
  await colClick(index, entries[next]);
}

async function colClick(index, entry) {
  const t = tab();
  t.trail = t.trail.slice(0, index).concat(entry.path);
  t.selection = new Set([entry.path]);
  t.focus = entry.path;
  await rebuildColumns(t);
  render();
  reveal(entry.path);
}

// Type a few letters to jump to the first name that starts with them.
function typeAhead(char) {
  const now = performance.now();
  S.typed = now - S.typedAt > 700 ? char : S.typed + char;
  S.typedAt = now;
  const entries = tab().listing?.entries ?? [];
  const hit = entries.find((e) => shownName(e, S.settings.finder.showExtensions).toLowerCase().startsWith(S.typed.toLowerCase()));
  if (hit) { select(hit.path); reveal(hit.path); }
}

// ---- operations -----------------------------------------------------------------------------------

function toast(message) {
  const el = h("div", { className: "toast", textContent: String(message).replace(/^Error:\s*/, "") });
  $("overlay").append(el);
  setTimeout(() => el.classList.add("out"), 3200);
  setTimeout(() => el.remove(), 3700);
}

async function act(work) {
  try { return await work(); } catch (error) { toast(error); return undefined; }
}

const inFolder = () => (tab().mode === "folder" && tab().path ? tab().path : null);

async function reloadAndSelect(paths) {
  const t = tab();
  await load(t, { silent: true });
  t.selection = new Set(paths.filter((p) => find(p)));
  t.focus = paths.at(-1) ?? null;
  t.anchor = t.focus;
  render();
  if (paths.length) reveal(paths.at(-1));
}

async function newFolder() {
  const dir = inFolder();
  if (!dir) return;
  const path = await act(() => invoke("finder_new_folder", { dir }));
  if (!path) return;
  await reloadAndSelect([path]);
  beginRename(path);
}

async function rename(path, name) {
  const dest = await act(() => invoke("finder_rename", { path, name }));
  if (dest) await reloadAndSelect([dest]); else render();
}

async function trash() {
  const items = selectedPaths();
  if (!items.length) return;
  closeQuickLook();
  // `act` answers undefined when the operation failed; a finished one answers null.
  if ((await act(() => invoke("finder_trash", { items }))) === undefined) return;
  tab().selection = new Set();
  tab().trail = [];
  await load(tab());
}

async function duplicate() {
  const items = selectedPaths();
  if (!items.length) return;
  const made = await act(() => invoke("finder_duplicate", { items }));
  if (made) await reloadAndSelect(made);
}

function copy(cut) {
  const items = selectedPaths();
  if (!items.length) return;
  invoke("finder_clipboard_set", { items, cut }).catch(toast);
  S.cut = cut ? new Set(items) : new Set();
  for (const el of $("stage").querySelectorAll(".item")) el.classList.toggle("cut", S.cut.has(el.dataset.path));
}

async function paste() {
  const dir = inFolder();
  if (!dir) return;
  const clip = await act(() => invoke("finder_clipboard_get"));
  if (!clip?.items?.length) return;
  const done = await act(() => invoke(clip.cut ? "finder_move" : "finder_copy", { items: clip.items, dir }));
  if (clip.cut) { S.cut = new Set(); invoke("finder_clipboard_set", { items: [], cut: false }).catch(() => {}); }
  if (done) await reloadAndSelect(done);
}

async function undo() {
  const label = await act(() => invoke("finder_undo"));
  if (label) { toast(`Undid ${label}`); await load(tab()); }
}

async function toggleTag(items, id) {
  if (!items.length) return;
  await act(() => invoke("finder_tag", { items, tag: id }));
  await load(tab(), { silent: true });
  render();
}

// Move or copy items onto a folder (drag and drop, or the sidebar).
async function dropOn(folder, items, copying) {
  const clean = items.filter((p) => !samePath(parentOf(p), folder) || copying).filter((p) => !samePath(p, folder));
  if (!clean.length) return;
  const done = await act(() => invoke(copying ? "finder_copy" : "finder_move", { items: clean, dir: folder }));
  if (done) await load(tab(), { silent: false });
}

// ---- rename in place --------------------------------------------------------------------------------

function beginRename(path) {
  const entry = find(path);
  const label = $("stage").querySelector(`.item[data-path="${CSS.escape(path)}"] .name`);
  if (!entry || !label || S.renaming) return;
  closeQuickLook();
  S.renaming = true;
  const row = label.closest(".item");
  row.draggable = false;
  const input = h("input", { className: "rename", value: entry.name, spellcheck: false, autocomplete: "off" });
  label.replaceWith(input);
  input.focus();
  input.setSelectionRange(0, stemLength(entry.name, entry.isDir));
  let finished = false;
  const finish = async (commit) => {
    if (finished) return;
    finished = true;
    S.renaming = false;
    if (commit && input.value !== entry.name) await rename(path, input.value);
    else render();
    $("stage").focus();
  };
  input.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter") { e.preventDefault(); finish(true); }
    else if (e.key === "Escape") { e.preventDefault(); finish(false); }
  });
  input.addEventListener("blur", () => finish(true));
  for (const type of ["pointerdown", "click", "dblclick", "dragstart"]) input.addEventListener(type, (e) => e.stopPropagation());
}

// ---- Quick Look, Get Info ------------------------------------------------------------------------------

function closeQuickLook() { if (ql.isOpen) ql.close(); }

function toggleQuickLook() {
  if (ql.isOpen) return ql.close();
  const entry = focused();
  if (!entry) return;
  const el = $("stage").querySelector(`.item[data-path="${CSS.escape(entry.path)}"]`);
  const pic = el?.querySelector("img.big, img.ico") ?? el;
  ql.open(entry, pic?.getBoundingClientRect() ?? null);
}

async function showInfo(entry) {
  const info = await act(() => invoke("finder_info", { path: entry.path }));
  if (!info) return;
  const e = info.entry;
  const rows = [
    ["Kind", e.kind],
    ["Size", info.sizeText],
    info.items != null ? ["Contains", plural(info.items, "item")] : null,
    ["Where", info.location || "This PC"],
    ["Created", fmtDate(e.created)],
    ["Modified", fmtDate(e.modified)],
    ["Last opened", fmtDate(info.accessed)],
    info.readOnly ? ["Attributes", "Read-only"] : null,
    e.tags.length ? ["Tags", e.tags.map((id) => S.tags.find((t) => t.id === id)?.name ?? id).join(", ")] : null,
  ].filter(Boolean);
  const pic = h("img", { className: "big", alt: "", draggable: false });
  attach(pic, e, 128, true);
  const close = () => scrim.remove();
  const scrim = h("div", { className: "scrim", onpointerdown: (ev) => { if (ev.target === scrim) close(); } },
    h("div", { className: "sheet info", role: "dialog" },
      h("div", { className: "info-head" }, pic, h("div", {}, h("div", { className: "info-name", textContent: e.name }), h("div", { className: "info-sub", textContent: `${e.kind} – ${e.isDir ? info.sizeText.split(" (")[0] : fmtSize(e.size)}` }))),
      h("dl", {}, rows.flatMap(([k, v]) => [h("dt", { textContent: k }), h("dd", { textContent: v })])),
      h("div", { className: "buttons" }, h("button", { className: "push default", textContent: "Done", onclick: close }))));
  scrim.addEventListener("keydown", (ev) => { if (ev.key === "Escape" || ev.key === "Enter") close(); });
  $("overlay").append(scrim);
  scrim.querySelector("button").focus();
}

function goToSheet() {
  const input = h("input", { className: "goto field", value: tab().path || "", spellcheck: false, placeholder: "C:\\Users\\…" });
  const close = () => scrim.remove();
  const submit = async () => {
    const path = input.value.trim().replace(/^["']|["']$/g, "");
    close();
    if (path) await go(path);
  };
  const scrim = h("div", { className: "scrim", onpointerdown: (ev) => { if (ev.target === scrim) close(); } },
    h("div", { className: "sheet", role: "dialog" },
      h("h3", { textContent: "Go to the folder" }), input,
      h("div", { className: "buttons" }, h("button", { className: "push", textContent: "Cancel", onclick: close }), h("button", { className: "push default", textContent: "Go", onclick: submit }))));
  input.addEventListener("keydown", (ev) => { ev.stopPropagation(); if (ev.key === "Enter") submit(); else if (ev.key === "Escape") close(); });
  $("overlay").append(scrim);
  input.focus();
  input.select();
}

async function fillGallery(main, entry) {
  const token = ++S.galleryToken;
  main.replaceChildren(h("div", { className: "ql-wait", textContent: "…" }));
  let preview;
  try { preview = await invoke("finder_preview", { path: entry.path }); } catch (_) { preview = { kind: "icon", url: null }; }
  if (token !== S.galleryToken || !main.isConnected) return;
  const body = preview.kind === "text"
    ? h("pre", { className: "ql-text", textContent: (preview.text || "").split("\n").slice(0, 40).join("\n") })
    : preview.url ? h("img", { className: preview.kind === "image" ? "ql-image" : "ql-icon", src: preview.url, alt: "", draggable: false }) : null;
  main.replaceChildren(...[body, h("div", { className: "gal-caption" }, h("b", { textContent: entry.name }), ` ${entry.kind}${entry.isDir ? "" : " – " + fmtSize(entry.size)}`)].filter(Boolean));
}

// ---- context menus ----------------------------------------------------------------------------------

const tagDots = (items) => ({
  dots: S.tags.map((tag) => ({ id: tag.id, name: tag.name, color: TAG_COLORS[tag.id], on: items.every((e) => e.tags.includes(tag.id)) })),
  onDot: (id) => toggleTag(items.map((e) => e.path), id),
});

function viewMenu() {
  const t = tab();
  return [
    { label: "Sort By", sub: SORTS.map(([key, label]) => ({ label, checked: t.sort.key === key, action: () => { t.sort = { key, ascending: true }; load(t); } })) },
    { label: "Group By", sub: GROUPS.map(([key, label]) => ({ label, checked: t.group === key, action: () => { t.group = key; load(t); } })) },
    { label: "View", sub: VIEWS.map(([key, label], i) => ({ label: `as ${label}`, shortcut: `Ctrl+${i + 1}`, checked: t.view === key, action: () => setView(key) })) },
  ];
}

const shellMenu = (paths) => invoke("finder_shell_menu", { items: paths }).catch(toast);

async function copyPaths(paths) {
  if (!paths.length) return;
  try { await navigator.clipboard.writeText(paths.join("\r\n")); toast(paths.length === 1 ? "Path copied" : `${paths.length} paths copied`); } catch (error) { toast(`Could not copy: ${error}`); }
}
const openTerminal = (path) => path && invoke("finder_open_terminal", { path }).catch(toast);
const pinned = (path) => S.pins.some((p) => folderKey(p) === folderKey(path));
function pin(path) {
  if (!path || pinned(path) || S.places.favorites.some((p) => folderKey(p.path) === folderKey(path))) return;
  S.pins.push(path);
  remember();
  renderSide();
  toast(`\u201c${baseName(path) || path}\u201d added to the sidebar`);
}
function unpin(path) {
  S.pins = S.pins.filter((p) => folderKey(p) !== folderKey(path));
  remember();
  renderSide();
}

function itemMenu() {
  const items = selected();
  const one = items.length === 1 ? items[0] : null;
  const folder = inFolder();
  return [
    one ? { label: "Open", action: () => open(one) } : { label: `Open ${plural(items.length, "item")}`, action: () => items.filter((e) => !e.isDir).forEach(open) },
    one?.isDir ? { label: "Open in New Tab", shortcut: "Middle-click", action: () => newTab(one.path) } : null,
    one?.isDir ? { label: "Open in New Window", action: () => invoke("finder_open_window", { path: one.path }) } : null,
    { label: one ? `Quick Look \u201c${one.name}\u201d` : `Quick Look ${plural(items.length, "item")}`, shortcut: "Space", action: toggleQuickLook },
    { separator: true },
    { label: "Get Info", shortcut: "Ctrl+I", action: () => items.slice(0, 1).forEach(showInfo) },
    { label: "Rename", shortcut: "Enter", disabled: !one || !folder && tab().mode === "tag", action: () => one && beginRename(one.path) },
    { label: "Duplicate", shortcut: "Ctrl+D", action: duplicate },
    { separator: true },
    { label: "Copy", shortcut: "Ctrl+C", action: () => copy(false) },
    { label: "Cut", shortcut: "Ctrl+X", action: () => copy(true) },
    { label: "Move to Trash", shortcut: "Del", action: trash },
    { separator: true },
    tagDots(items),
    { separator: true },
    { label: items.length > 1 ? "Copy Paths" : "Copy Path", shortcut: "Ctrl+Alt+C", action: () => copyPaths(items.map((e) => e.path)) },
    one?.isDir ? { label: "Open in Terminal", shortcut: "Ctrl+Alt+T", action: () => openTerminal(one.path) } : null,
    one?.isDir && !pinned(one.path) ? { label: "Add to Sidebar", action: () => pin(one.path) } : null,
    { label: "Show in Explorer", action: () => invoke("finder_reveal", { path: items[0].path }) },
    { label: "Show more options", action: () => shellMenu(items.map((e) => e.path)) },
  ].filter(Boolean);
}

function backgroundMenu() {
  const folder = inFolder();
  return [
    { label: "New Folder", shortcut: "Ctrl+Shift+N", disabled: !folder, action: newFolder },
    { label: "Paste", shortcut: "Ctrl+V", disabled: !folder, action: paste },
    { separator: true },
    ...viewMenu(),
    { separator: true },
    { label: "Get Info", shortcut: "Ctrl+I", disabled: !folder, action: () => folder && showInfo({ path: folder, name: baseName(folder), isDir: true }) },
    { label: "Copy Path", shortcut: "Ctrl+Alt+C", disabled: !folder, action: () => copyPaths([folder]) },
    { label: "Open in Terminal", shortcut: "Ctrl+Alt+T", disabled: !folder, action: () => openTerminal(folder) },
    { label: S.previewOn ? "Hide Preview" : "Show Preview", shortcut: "Ctrl+Shift+P", action: togglePreview },
    { separator: true },
    { label: "Show more options", disabled: !folder, action: () => folder && shellMenu([folder]) },
  ];
}

// the menu of a sidebar row
function placeMenu(path, custom) {
  const real = path && !path.startsWith("shell:");
  return [
    { label: "Open", action: () => (path.startsWith("shell:") ? invoke("finder_open", { path }) : go(path)) },
    real ? { label: "Open in New Tab", action: () => newTab(path) } : null,
    real ? { label: "Open in New Window", action: () => invoke("finder_open_window", { path }) } : null,
    { separator: true },
    real ? { label: "Copy Path", action: () => copyPaths([path]) } : null,
    real ? { label: "Open in Terminal", action: () => openTerminal(path) } : null,
    real ? { label: "Show in Explorer", action: () => invoke("finder_reveal", { path }) } : null,
    custom ? { separator: true } : null,
    custom ? { label: "Remove from Sidebar", action: () => unpin(path) } : null,
  ].filter(Boolean);
}

// ---- stage events (delegated) -----------------------------------------------------------------------

function wireStage() {
  const stage = $("stage");
  const itemOf = (e) => e.target.closest?.(".item");
  const entryOf = (el) => (el ? find(el.dataset.path) : null);
  const columnOf = (el) => (el?.closest(".col") ? Number(el.closest(".col").dataset.col) : -1);

  stage.addEventListener("click", (e) => {
    if (S.renaming) return;
    const disc = e.target.closest?.(".disc");
    if (disc) { toggleFolder(disc.closest(".item").dataset.path); return; }
    const el = itemOf(e), entry = entryOf(el);
    if (!entry) { if (!e.target.closest(".th, .inspector")) clearSelection(); return; }
    if (tab().view === "columns") { colClick(columnOf(el), entry); return; }
    select(entry.path, { extend: e.shiftKey, toggle: e.ctrlKey || e.metaKey });
  });
  stage.addEventListener("dblclick", (e) => {
    const entry = entryOf(itemOf(e));
    if (!entry || S.renaming) return;
    if (entry.isDir && (e.ctrlKey || e.metaKey)) newTab(entry.path); // Ctrl+double-click: a new tab
    else open(entry);
  });
  // the middle button opens a folder in a new tab, as in a browser
  stage.addEventListener("auxclick", (e) => {
    const entry = entryOf(itemOf(e));
    if (e.button === 1 && entry?.isDir) { e.preventDefault(); newTab(entry.path); }
  });
  stage.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    const el = itemOf(e), entry = entryOf(el);
    if (entry) {
      if (!tab().selection.has(entry.path)) { tab().view === "columns" ? colClick(columnOf(el), entry) : select(entry.path); }
      showMenu(e.clientX, e.clientY, itemMenu());
    } else {
      showMenu(e.clientX, e.clientY, backgroundMenu());
    }
  });
  stage.addEventListener("scroll", () => { if (tab().view !== "columns") tab().scroll = stage.scrollTop; }, { passive: true });

  // drag and drop inside the window
  stage.addEventListener("dragstart", (e) => {
    const el = itemOf(e), entry = entryOf(el);
    if (!entry) return;
    if (!tab().selection.has(entry.path)) select(entry.path);
    S.dragging = selectedPaths();
    e.dataTransfer.effectAllowed = "copyMove";
    e.dataTransfer.setData("text/plain", S.dragging.join("\n"));
  });
  stage.addEventListener("dragend", () => { S.dragging = null; clearDropMarks(); });
  stage.addEventListener("dragover", (e) => {
    const el = itemOf(e);
    if (!S.dragging || !el || !el.dataset.dir || S.dragging.some((p) => samePath(p, el.dataset.path))) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = e.ctrlKey ? "copy" : "move";
    clearDropMarks();
    el.classList.add("drop");
  });
  stage.addEventListener("dragleave", (e) => { if (!stage.contains(e.relatedTarget)) clearDropMarks(); });
  stage.addEventListener("drop", (e) => {
    const el = itemOf(e);
    if (!S.dragging || !el?.dataset.dir) return;
    e.preventDefault();
    clearDropMarks();
    dropOn(el.dataset.path, S.dragging, e.ctrlKey);
  });
}

function clearDropMarks() { for (const el of document.querySelectorAll(".drop")) el.classList.remove("drop"); }

// A sidebar item, a tab or a path-bar step that accepts dropped files.
function dropTarget(el, path) {
  el.addEventListener("dragover", (e) => {
    if (!S.dragging) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = e.ctrlKey ? "copy" : "move";
    el.classList.add("drop");
  });
  el.addEventListener("dragleave", () => el.classList.remove("drop"));
  el.addEventListener("drop", (e) => {
    if (!S.dragging) return;
    e.preventDefault();
    el.classList.remove("drop");
    dropOn(path, S.dragging, e.ctrlKey);
  });
}

// ---- chrome ---------------------------------------------------------------------------------------------

const crumbsOf = (path) => {
  const crumbs = [{ name: "This PC", path: "" }];
  const parts = path.split(/[\\/]+/).filter(Boolean);
  let acc = "";
  parts.forEach((part, i) => {
    acc = i === 0 ? `${part}\\` : joinPath(acc, part);
    crumbs.push({ name: part, path: acc });
  });
  return crumbs;
};

const driveName = (path) => S.places.locations.find((p) => samePath(p.path, path))?.name;

function titleOf(t) {
  if (t.mode === "tag") return `${S.tags.find((x) => x.id === t.tag)?.name ?? "Tag"} tag`;
  if (t.mode === "search") return `Searching \u201c${t.query}\u201d`;
  if (!t.path) return "This PC";
  return driveName(t.path) ?? (baseName(t.path) || t.path);
}

function renderToolbar(t) {
  $("back").disabled = !t.history.canBack;
  $("fwd").disabled = !t.history.canForward;
  if (!S.editingPath) $("title").replaceChildren(h("span", { textContent: titleOf(t) }), t.mode === "folder" && t.path ? h("span", { className: "chev" }, glyph("chevron", 10)) : null);
  setSidebar(S.sideHidden);
  for (const b of document.querySelectorAll(".seg.views button")) b.setAttribute("aria-pressed", String(b.dataset.view === t.view));
  $("preview-toggle").setAttribute("aria-pressed", String(S.previewOn));
  $("preview-toggle").dataset.tip = S.previewOn ? "Hide Preview (Ctrl+Shift+P)" : "Show Preview (Ctrl+Shift+P)";
  $("act-trash").disabled = !t.selection.size;
  $("act-tag").disabled = !t.selection.size;
  $("act-new").disabled = !(t.mode === "folder" && t.path);
  $("search").disabled = !t.path && t.mode === "folder";
  $("search").placeholder = t.mode === "search" || t.path ? `Search ${t.path ? `“${titleOf({ ...t, mode: "folder" })}”` : ""}`.trim() : "";
}

// The sidebar slides away and back; the traffic lights move into the toolbar while it is hidden, and the
// sidebar's glass follows it frame by frame.
let sideShown = null;
function setSidebar(hidden) {
  if (sideShown === !hidden) return;
  sideShown = !hidden;
  $("window").classList.toggle("no-side", hidden);
  const lights = document.querySelector(".lights");
  if (lights) (hidden ? $("lights-slot") : $("lights")).append(lights);
  $("side-toggle").dataset.tip = hidden ? "Show Sidebar" : "Hide Sidebar";
  kit.glass.follow(460);
}

// The title is the folder's name; a click (or Ctrl+L) turns it into a field for typing a path.
function editPath() {
  const t = tab();
  if (S.editingPath) return;
  S.editingPath = true;
  const field = $("path");
  $("title").hidden = true;
  field.hidden = false;
  field.value = t.mode === "folder" ? t.path : t.root || "";
  field.focus();
  field.select();
  kit.glass.sync();
}
function endPathEdit() {
  S.editingPath = false;
  $("path").hidden = true;
  $("title").hidden = false;
  renderToolbar(tab());
}
async function submitPath() {
  const path = $("path").value.trim().replace(/^["']|["']$/g, "");
  endPathEdit();
  if (path && !samePath(path, tab().path)) await go(path);
  $("stage").focus();
}

function togglePreview() {
  S.previewOn = !S.previewOn;
  remember();
  renderToolbar(tab());
  renderPreview(tab());
}

// The preview pane (View > Show Preview): what is selected, bigger, with its details and the usual actions.
let previewToken = 0;
async function renderPreview(t) {
  const pane = $("preview");
  pane.hidden = !S.previewOn;
  if (pane.hidden) { pane.replaceChildren(); return; }
  const chosen = selected();
  const token = ++previewToken;
  if (chosen.length !== 1) {
    const entries = t.listing?.entries ?? [];
    const bytes = chosen.filter((e) => !e.isDir).reduce((sum, e) => sum + e.size, 0);
    pane.replaceChildren(h("div", { className: "pv-empty", textContent: chosen.length > 1 ? `${plural(chosen.length, "item")} selected${bytes ? `\n${fmtSize(bytes)}` : ""}` : entries.length ? "Select an item to see it here" : "" }));
    return;
  }
  const e = chosen[0];
  const pic = h("div", { className: "pv-pic" });
  const fallback = h("img", { className: "ql-icon", alt: "", draggable: false });
  attach(fallback, e, 256, true);
  pic.append(fallback);
  const info = h("dl", { className: "pv-info" });
  const rows = [["Kind", e.kind], e.isDir ? null : ["Size", fmtSize(e.size)], ["Modified", fmtDate(e.modified)], e.created ? ["Created", fmtDate(e.created)] : null, ["Where", parentOf(e.path)]].filter(Boolean);
  info.append(...rows.flatMap(([k, v]) => [h("dt", { textContent: k }), h("dd", { textContent: v })]));
  const actions = h("div", { className: "pv-actions" },
    h("button", { className: "push", textContent: "Open", onclick: () => open(e) }),
    h("button", { className: "push", textContent: e.isDir ? "New Tab" : "Quick Look", onclick: () => (e.isDir ? newTab(e.path) : toggleQuickLook()) }));
  pane.replaceChildren(pic, h("div", { className: "pv-name", textContent: e.name }), h("div", { className: "pv-kind", textContent: e.kind }), info, actions);
  // the real preview, when there is one: a picture, or the first lines of a text
  if (e.isDir) {
    invoke("finder_info", { path: e.path }).then((more) => {
      if (token !== previewToken || more?.items == null) return;
      info.prepend(h("dt", { textContent: "Contains" }), h("dd", { textContent: plural(more.items, "item") }));
    }).catch(() => {});
    return;
  }
  let preview = null;
  try { preview = await invoke("finder_preview", { path: e.path }); } catch (_) {}
  if (token !== previewToken || !preview) return;
  if (preview.kind === "text") pic.replaceChildren(h("pre", { className: "ql-text", textContent: (preview.text || "").split("\n").slice(0, 30).join("\n") }));
  else if (preview.kind === "image" && preview.url) pic.replaceChildren(h("img", { src: preview.url, alt: "", draggable: false }));
}

function renderTabs() {
  const bar = $("tabs");
  bar.hidden = S.tabs.length < 2;
  $("content").classList.toggle("has-tabs", !bar.hidden);
  if (bar.hidden) { bar.replaceChildren(); return; }
  bar.replaceChildren(
    ...S.tabs.map((t, i) => {
      const el = h("div", { className: `tab ${i === S.at ? "on" : ""}`, role: "tab", onclick: () => switchTab(i) },
        h("span", { className: "t", textContent: titleOf(t) }),
        h("button", { className: "x", title: "Close tab", onclick: (e) => { e.stopPropagation(); closeTab(i); } }, glyph("close", 9)));
      return el;
    }),
    h("button", { className: "tab-new", title: "New tab", onclick: () => newTab() }, glyph("plus", 12)));
}

function renderSide() {
  const t = tab();
  const nav = $("side");
  const row = (place, extra = {}) => {
    const active = t.mode === "folder" && samePath(t.path, place.path);
    const button = h("button", { className: `side-item ${active ? "on" : ""}`, onclick: (e) => (place.path === TRASH ? invoke("finder_open", { path: TRASH }) : e.ctrlKey ? newTab(place.path) : go(place.path)) },
      glyph(place.icon, 16), h("span", { className: "label", textContent: place.name }));
    button.addEventListener("contextmenu", (e) => { e.preventDefault(); e.stopPropagation(); showMenu(e.clientX, e.clientY, placeMenu(place.path, !!extra.pinned)); });
    if (place.total) {
      const used = Math.max(0, Math.min(1, 1 - place.free / place.total));
      const bar = h("i", { className: "bar" }, h("b"));
      bar.firstChild.style.width = `${Math.round(used * 100)}%`;
      bar.title = `${fmtSize(place.free)} free of ${fmtSize(place.total)}`;
      button.append(bar);
    }
    if (place.path !== TRASH) dropTarget(button, place.path);
    Object.assign(button.dataset, extra);
    return button;
  };
  // a section header with a chevron that folds the section, as in the macOS sidebar
  const section = (title, rows, onHead) => {
    if (!rows.length && !onHead) return [];
    const folded = S.folded.has(title);
    const head = h("button", { className: `side-title ${folded ? "folded" : ""}`, onclick: () => { if (S.folded.has(title)) S.folded.delete(title); else S.folded.add(title); remember(); renderSide(); kit.glass.sync(); } },
      h("span", { textContent: title }), h("span", { className: "fold" }, glyph("chevron", 10)));
    onHead?.(head);
    return folded ? [head] : [head, ...rows];
  };
  // a folder dragged onto "Favorites" is pinned there
  const pinTarget = (head) => {
    head.addEventListener("dragover", (e) => { if (S.dragging?.length) { e.preventDefault(); e.dataTransfer.dropEffect = "link"; head.classList.add("drop"); } });
    head.addEventListener("dragleave", () => head.classList.remove("drop"));
    head.addEventListener("drop", (e) => {
      head.classList.remove("drop");
      if (!S.dragging) return;
      e.preventDefault();
      for (const path of S.dragging) if (find(path)?.isDir) pin(path);
    });
  };
  const thisPc = { name: "This PC", path: "", icon: "desktop" };
  const pins = S.pins.map((path) => row({ name: baseName(path) || path, path, icon: "folder" }, { pinned: "1" }));
  const recents = S.recents
    .filter((path) => !S.places.favorites.some((p) => samePath(p.path, path)) && !pinned(path))
    .slice(0, 5)
    .map((path) => row({ name: baseName(path) || driveName(path) || path, path, icon: "clock" }));
  nav.replaceChildren(
    ...section("Favorites", [...S.places.favorites.map((p) => row(p)), ...pins], pinTarget),
    ...section("Recents", recents),
    ...section("Locations", [row(thisPc), ...S.places.locations.map((p) => row(p))]),
    ...(S.settings.finder.showTagsInSidebar
      ? section("Tags", S.tags.map((tag) => {
        const dot = h("i", { className: "tagdot" });
        dot.style.setProperty("--tag", TAG_COLORS[tag.id]);
        const button = h("button", { className: `side-item ${t.mode === "tag" && t.tag === tag.id ? "on" : ""}`, onclick: () => openTag(tag.id) }, dot, h("span", { className: "label", textContent: tag.name }));
        return button;
      }))
      : []));
}

function renderStage(t) {
  const host = $("stage");
  host.replaceChildren();
  host.className = `stage view-${t.view}${t.fresh ? " enter" : ""}`;
  t.fresh = false;
  if (!t.listing) { host.append(h("div", { className: "empty", textContent: "Loading\u2026" })); return; }
  if (t.error) { host.append(h("div", { className: "empty error" }, h("b", { textContent: "Cannot open this folder" }), h("div", { textContent: t.error }))); return; }
  if (!t.listing.entries.length && t.view !== "columns") {
    host.append(h("div", { className: "empty", textContent: t.mode === "search" ? `No results for \u201c${t.query}\u201d` : t.mode === "tag" ? "No items with this tag" : "This folder is empty" }));
    return;
  }
  renderers[t.view](app, t, host);
  if (t.view !== "columns") host.scrollTop = t.scroll;
}

function renderFooter(t) {
  const entries = t.listing?.entries ?? [];
  const chosen = selected();
  const bar = $("pathbar");
  bar.hidden = !S.settings.finder.showPathBar;
  if (!bar.hidden) {
    const here = chosen.length === 1 ? chosen[0].path : t.mode === "folder" ? t.path : "";
    const crumbs = t.mode === "folder" || chosen.length === 1 ? crumbsOf(here) : [];
    bar.replaceChildren(...crumbs.flatMap((crumb, i) => {
      const last = i === crumbs.length - 1;
      const label = i === 1 ? driveName(crumb.path) ?? crumb.name : crumb.name;
      const step = h("button", { className: `crumb ${last ? "last" : ""}`, onclick: () => { if (!last || chosen.length) go(crumb.path); } },
        glyph(i === 0 ? "desktop" : i === 1 ? "drive" : "folder", 12), h("span", { textContent: label }));
      if (!last || chosen.length !== 1) dropTarget(step, crumb.path);
      return last ? [step] : [step, h("span", { className: "sep" }, glyph("chevron", 9))];
    }));
  }
  bar.scrollLeft = bar.scrollWidth; // a long path shows its end
  // the icon size, right where the icons are (Icons and Gallery)
  const zoom = $("zoom");
  zoom.hidden = t.view !== "icons" && t.view !== "gallery";
  if (!zoom.hidden && !zoom.firstChild) {
    const slider = h("input", { type: "range", min: 0.6, max: 1.8, step: 0.05, title: "Icon size" });
    slider.addEventListener("input", () => {
      const host = $("stage");
      host.style.setProperty("--tile", `${Math.round(64 * Number(slider.value))}px`);
    });
    slider.addEventListener("change", () => invoke("settings_set", { path: "finder.iconSize", value: Number(slider.value) }));
    zoom.append(glyph("icons", 11), slider, glyph("icons", 15));
  }
  if (!zoom.hidden) zoom.querySelector("input").value = S.settings.finder.iconSize;
  const status = $("status");
  status.hidden = !S.settings.finder.showStatusBar;
  $("content").querySelector(".statusline").hidden = status.hidden && zoom.hidden;
  if (status.hidden) return;
  if (chosen.length) {
    const bytes = chosen.filter((e) => !e.isDir).reduce((sum, e) => sum + e.size, 0);
    status.textContent = `${chosen.length} of ${plural(entries.length, "item")} selected${bytes ? `, ${fmtSize(bytes)}` : ""}`;
  } else if (t.mode === "search") {
    status.textContent = `${plural(entries.length, "result")}${t.listing?.complete === false ? " (more not shown)" : ""}`;
  } else {
    status.textContent = `${plural(entries.length, "item")}${t.listing?.free != null ? `, ${fmtSize(t.listing.free)} available` : ""}`;
  }
}

function render() {
  const t = tab();
  if (!t) return;
  renderToolbar(t);
  renderTabs();
  renderSide();
  renderStage(t);
  renderFooter(t);
  renderPreview(t);
  win.setTitle(`${titleOf(t)}`).catch(() => {});
  kit.glass.sync();
}

// ---- tabs, views --------------------------------------------------------------------------------------

async function switchTab(i) {
  closeQuickLook();
  S.at = i;
  $("search").value = tab().mode === "search" ? tab().query : "";
  render();
  load(tab(), { silent: true });
}

async function newTab(path) {
  const t = makeTab(path ?? tab().path ?? "", tab().view);
  S.tabs.splice(S.at + 1, 0, t);
  S.at += 1;
  $("search").value = "";
  await load(t);
}

function closeTab(i) {
  if (S.tabs.length === 1) { kit.closeWindow(win); return; }
  S.tabs.splice(i, 1);
  S.at = i < S.at ? S.at - 1 : Math.min(S.at, S.tabs.length - 1);
  $("search").value = tab().mode === "search" ? tab().query : "";
  render();
}

async function setView(view) {
  const t = tab();
  if (t.view === view) return;
  closeQuickLook();
  t.view = view;
  t.fresh = true;
  noteView(t);
  if (view === "columns") {
    const entry = focused();
    t.trail = entry && t.listing?.entries.some((e) => e.path === entry.path) ? [entry.path] : [];
    await rebuildColumns(t);
  }
  render();
}

// ---- search ------------------------------------------------------------------------------------------

let searchTimer = 0;
function onSearchInput() {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(runSearch, 280);
}

async function runSearch() {
  const t = tab();
  const text = $("search").value.trim();
  if (!text) { await endSearch(); return; }
  if (t.mode !== "search") {
    if (!t.path) return;
    t.root = t.mode === "folder" ? t.path : t.root;
    t.trail = [];
    t.selection = new Set();
  }
  t.mode = "search";
  t.query = text;
  await load(t);
}

async function endSearch() {
  const t = tab();
  clearTimeout(searchTimer);
  invoke("finder_search_cancel").catch(() => {});
  $("search").value = "";
  if (t.mode !== "search") return;
  t.mode = "folder";
  t.query = "";
  t.path = t.root;
  await load(t);
}

// ---- keyboard ------------------------------------------------------------------------------------------

function onKey(e) {
  if (S.renaming || e.target.closest?.(".sheet")) return;
  const field = e.target.matches?.("input, textarea, select");
  const ctrl = e.ctrlKey || e.metaKey;
  if (field) {
    // Typing in the search field (or a pop-up) is the field's own business, except these.
    if (e.target.id === "search") {
      if (e.key === "Escape") { e.preventDefault(); endSearch().then(() => $("stage").focus()); }
      else if (e.key === "Enter") { e.preventDefault(); clearTimeout(searchTimer); runSearch(); }
      else if (e.key === "ArrowDown") { e.preventDefault(); $("stage").focus(); }
    }
    if (e.target.id === "path") {
      if (e.key === "Escape") { e.preventDefault(); endPathEdit(); $("stage").focus(); }
      else if (e.key === "Enter") { e.preventDefault(); submitPath(); }
    }
    return;
  }
  const key = e.key;
  const t = tab();
  const handled = (fn) => { e.preventDefault(); fn(); };
  // the places of the Go menu: Desktop, Documents, Downloads, Home
  const goPlace = (icon) => { const place = S.places.favorites.find((p) => p.icon === icon); if (place) go(place.path); };
  if (ctrl && e.shiftKey && key.toLowerCase() === "d") return handled(() => goPlace("desktop"));
  if (ctrl && e.shiftKey && key.toLowerCase() === "o") return handled(() => goPlace("documents"));
  if (ctrl && e.shiftKey && key.toLowerCase() === "l") return handled(() => goPlace("downloads"));
  if (ctrl && e.shiftKey && key.toLowerCase() === "h") return handled(() => goPlace("home"));
  if (ctrl && e.shiftKey && key.toLowerCase() === "p") return handled(togglePreview);
  if (ctrl && e.shiftKey && key.toLowerCase() === "s") return handled(() => { S.sideHidden = !S.sideHidden; remember(); renderToolbar(t); });
  if (ctrl && e.altKey && key.toLowerCase() === "c") return handled(() => copyPaths(selected().length ? selectedPaths() : [inFolder()].filter(Boolean)));
  if (ctrl && e.altKey && key.toLowerCase() === "t") return handled(() => openTerminal(selected().length === 1 && focused()?.isDir ? focused().path : inFolder()));
  if (ctrl && !e.shiftKey && key.toLowerCase() === "l") return handled(editPath);
  if (ctrl && e.shiftKey && key.toLowerCase() === "n") return handled(newFolder);
  if (ctrl && e.shiftKey && key.toLowerCase() === "g") return handled(editPath);
  if (ctrl && e.shiftKey && key === ".") return handled(() => invoke("settings_set", { path: "finder.showHidden", value: !S.settings.finder.showHidden }));
  if (ctrl && key.toLowerCase() === "n") return handled(() => invoke("finder_open_window", { path: t.path || null }));
  if (ctrl && key.toLowerCase() === "t") return handled(() => newTab());
  if (ctrl && key.toLowerCase() === "w") return handled(() => closeTab(S.at));
  if (ctrl && key === "Tab") return handled(() => switchTab((S.at + (e.shiftKey ? S.tabs.length - 1 : 1)) % S.tabs.length));
  if (ctrl && key.toLowerCase() === "f") return handled(() => { $("search").focus(); $("search").select(); });
  if (ctrl && key.toLowerCase() === "a") return handled(selectAll);
  if (ctrl && key.toLowerCase() === "c") return handled(() => copy(false));
  if (ctrl && key.toLowerCase() === "x") return handled(() => copy(true));
  if (ctrl && key.toLowerCase() === "v") return handled(paste);
  if (ctrl && key.toLowerCase() === "d") return handled(duplicate);
  if (ctrl && key.toLowerCase() === "z") return handled(undo);
  if (ctrl && key.toLowerCase() === "i") return handled(() => focused() && showInfo(focused()));
  if (ctrl && key.toLowerCase() === "r") return handled(() => load(t));
  if (ctrl && key.toLowerCase() === "o") return handled(() => selected().forEach(open));
  if (ctrl && /^[1-4]$/.test(key)) return handled(() => setView(VIEWS[Number(key) - 1][0]));
  if (ctrl && key === "ArrowUp") return handled(up);
  if (ctrl && key === "ArrowDown") return handled(() => selected().forEach(open));
  if (ctrl && key === "Backspace") return handled(trash);
  if (e.altKey && key === "ArrowLeft") return handled(back);
  if (e.altKey && key === "ArrowRight") return handled(forward);
  if (e.altKey && key === "ArrowUp") return handled(up);
  if (ctrl || e.altKey) return;
  if (key === "Escape") {
    return handled(() => {
      if (menuOpen()) closeMenu();
      else if (ql.isOpen) ql.close();
      else if (t.mode === "search") endSearch();
      else clearSelection();
    });
  }
  if (key === " ") return handled(toggleQuickLook);
  if (key === "Enter" || key === "F2") return handled(() => { const items = selected(); if (items.length === 1) beginRename(items[0].path); });
  if (key === "Delete") return handled(trash);
  if (key === "Backspace") return handled(back);
  if (key.startsWith("Arrow")) return handled(() => arrow(key, e.shiftKey));
  if (key === "Home" || key === "End") {
    return handled(() => { const entries = t.listing?.entries ?? []; const entry = key === "Home" ? entries[0] : entries.at(-1); if (entry) { select(entry.path); reveal(entry.path); } });
  }
  if (key.length === 1 && key !== " ") typeAhead(key);
}

// ---- start --------------------------------------------------------------------------------------------

const dark = window.matchMedia("(prefers-color-scheme: dark)");
function applyTheme() {
  const mode = S.settings.appearance.mode;
  document.documentElement.dataset.theme = mode === "dark" || (mode === "auto" && dark.matches) ? "dark" : "light";
  document.documentElement.style.setProperty("--accent", S.settings.appearance.accentColor);
  document.documentElement.toggleAttribute("data-reduce-motion", !!S.settings.dock.reducedMotion);
  document.documentElement.toggleAttribute("data-reduce-transparency", !!S.settings.accessibility?.reduceTransparency);
}

let listingPrefs = "";
const prefsOf = (s) => `${s.finder.showHidden}|${s.finder.foldersOnTop}`;

// Hidden files and the folder order change what the backend returns; everything else is only drawing.
function onSettings(next) {
  S.settings = next;
  applyTheme();
  const prefs = prefsOf(next);
  if (prefs !== listingPrefs) { listingPrefs = prefs; for (const t of S.tabs) t.sig = ""; load(tab()); }
  else render();
}

function buildChrome() {
  $("lights").prepend(kit.trafficLights({ close: () => kit.closeWindow(win), minimize: () => win.minimize(), zoom: () => win.toggleMaximize() }));
  $("back").append(glyph("back", 17));
  $("fwd").append(glyph("forward", 17));
  $("back").onclick = back;
  $("fwd").onclick = forward;
  // the views, always in reach
  for (const b of document.querySelectorAll(".seg.views button")) {
    b.append(glyph(b.dataset.view, 16));
    b.onclick = () => setView(b.dataset.view);
  }
  // the actions capsule, as in the macOS toolbar
  $("act-opts").append(glyph("sliders", 17));
  $("act-new").append(glyph("folderplus", 17));
  $("act-tag").append(glyph("tag", 17));
  $("act-trash").append(glyph("trashcan", 17));
  $("act-more").append(glyph("ellipsis", 17));
  $("act-new").onclick = newFolder;
  $("act-trash").onclick = trash;
  const below = (id) => { const r = $(id).getBoundingClientRect(); return [Math.min(r.left, innerWidth - 250), r.bottom + 8]; };
  $("act-tag").onclick = () => { const items = selected(); if (items.length) showMenu(...below("act-tag"), [tagDots(items)]); };
  $("act-opts").onclick = () => showMenu(...below("act-opts"), viewMenu());
  $("act-more").onclick = () => showMenu(...below("act-more"), selected().length ? itemMenu() : backgroundMenu());
  $("preview-toggle").append(glyph("inspector", 17));
  $("preview-toggle").onclick = togglePreview;
  $("side-toggle").append(glyph("sidebar", 17));
  $("side-toggle").onclick = () => { S.sideHidden = !S.sideHidden; remember(); renderToolbar(tab()); };
  $("title").onclick = editPath;
  $("path").addEventListener("blur", () => { if (S.editingPath) endPathEdit(); });
  $("search").addEventListener("input", onSearchInput);
  $("search").before(glyph("search", 14));
  // the toolbar's capsules are Liquid Glass that bends the list scrolling under them
  liquidAll(document);
}

async function start() {
  recall();
  S.settings = await invoke("settings_get");
  listingPrefs = prefsOf(S.settings);
  applyTheme();
  const [places, tags, path] = await Promise.all([invoke("finder_places"), invoke("finder_tags"), invoke("finder_start")]);
  S.places = places;
  S.tags = tags;
  const first = makeTab(path);
  const known = S.views[folderKey(path)];
  if (known && renderers[known]) first.view = known;
  S.tabs.push(first);
  noteVisit(path);
  buildChrome();
  wireStage();
  addEventListener("keydown", onKey);
  await load(tab());
  render();
  $("stage").focus();
  kit.glass.attach(invoke);
  listen("settings:all", (event) => onSettings(event.payload));
  dark.addEventListener("change", () => invoke("settings_get").then((s) => { S.settings = s; applyTheme(); }));
  // Folders are watched by looking again every few seconds while the window is in front.
  setInterval(() => {
    const t = tab();
    if (document.hasFocus() && t.mode === "folder" && !S.renaming && !menuOpen() && !S.dragging) load(t, { silent: true });
  }, 2500);
  addEventListener("pointerdown", (e) => { if (!e.target.closest?.(".menu") && !e.target.closest?.("input, select, textarea")) $("stage").focus({ preventScroll: true }); });
}

start().catch((error) => { document.body.textContent = `Finder failed to start: ${error}`; });
