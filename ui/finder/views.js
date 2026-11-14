// The four views of a folder. They only build DOM; clicks, drags and menus are handled by
// delegation in finder.js, which finds items by `.item[data-path]` (and `.col[data-col]`).
import { attach, glyph } from "./icons.js";
import { fmtDate, fmtSize, shownName } from "./format.js";

const h = (tag, props = {}, ...kids) => {
  const el = Object.assign(document.createElement(tag), props);
  for (const kid of kids.flat()) if (kid != null) el.append(kid);
  return el;
};

export const TAG_COLORS = { red: "#ff453a", orange: "#ff9f0a", yellow: "#ffd60a", green: "#32d74b", blue: "#0a84ff", purple: "#bf5af2", gray: "#98989d" };

const isDrive = (entry) => /^[A-Za-z]:\\?$/.test(entry.path);
export const parentOf = (path) => path.replace(/[\\/][^\\/]*$/, "") || path;

function tagDots(entry) {
  if (!entry.tags?.length) return null;
  const span = h("span", { className: "tagdots" });
  for (const tag of entry.tags) {
    const dot = h("i");
    dot.style.setProperty("--tag", TAG_COLORS[tag] || "#98989d");
    span.append(dot);
  }
  return span;
}

function item(app, entry, className) {
  const el = h("div", { className: `item ${className}`, draggable: true });
  el.dataset.path = entry.path;
  el.dataset.dir = entry.isDir ? "1" : "";
  if (app.tab.selection.has(entry.path)) el.classList.add("sel");
  if (app.cut.has(entry.path)) el.classList.add("cut");
  if (entry.hidden) el.classList.add("faint");
  return el;
}

const nameOf = (app, entry) => h("span", { className: "name", textContent: shownName(entry, app.settings.finder.showExtensions) });

function icon(entry, size, thumbs, className = "ico") {
  const img = h("img", { className, alt: "", draggable: false });
  attach(img, entry, size, thumbs);
  return img;
}

// Entries cut into their groups (one group with no title when the folder is not grouped).
function sections(listing) {
  if (!listing.groups.length) return [{ title: null, items: listing.entries }];
  return listing.groups.map((group) => ({ title: group.title, items: listing.entries.slice(group.start, group.start + group.len) }));
}

// ---- List ---------------------------------------------------------------------------------------

export function renderList(app, tab, host) {
  const head = h("div", { className: "list-head" });
  for (const [key, label] of [["name", "Name"], ["modified", "Date Modified"], ["size", "Size"], ["kind", "Kind"]]) {
    const on = tab.sort.key === key;
    const th = h("button", { className: `th th-${key}`, onclick: () => app.sortBy(key) },
      label, on ? h("span", { className: "sorted" }, glyph(tab.sort.ascending ? "up" : "down", 11)) : null);
    if (on) th.dataset.on = "1";
    head.append(th);
  }
  const body = h("div", { className: "list-body" });
  let count = 0;
  const emit = (entry, depth) => {
    const row = item(app, entry, "lrow");
    if (count++ % 2) row.classList.add("alt");
    if (depth > 0) row.classList.add("nested");
    // a triangle for folders that can be opened in place (not in search results, not drives)
    const expandable = entry.isDir && !isDrive(entry) && tab.mode === "folder";
    const open = expandable && app.isOpen(tab, entry.path);
    const disc = expandable ? h("button", { className: `disc ${open ? "open" : ""}`, tabIndex: -1 }, glyph("chevron", 10)) : h("span", { className: "disc none" });
    const nameCell = h("span", { className: "c-name" }, disc, icon(entry, 32, false), nameOf(app, entry), tagDots(entry));
    nameCell.style.paddingLeft = `${6 + depth * 18}px`;
    if (tab.mode === "search") nameCell.append(h("span", { className: "where", textContent: parentOf(entry.path) }));
    row.append(
      nameCell,
      h("span", { className: "c-mod", textContent: fmtDate(entry.modified) }),
      h("span", { className: "c-size", textContent: entry.isDir && !isDrive(entry) ? "--" : fmtSize(entry.size) }),
      h("span", { className: "c-kind", textContent: entry.kind }));
    body.append(row);
  };
  if (tab.mode === "folder" && !tab.listing.groups.length) {
    for (const { entry, depth } of app.rows(tab)) emit(entry, depth);
  } else {
    for (const section of sections(tab.listing)) {
      if (section.title) body.append(h("div", { className: "group-head" }, section.title, h("span", { className: "count", textContent: String(section.items.length) })));
      for (const entry of section.items) emit(entry, 0);
    }
  }
  host.append(head, body);
}

// ---- Icons --------------------------------------------------------------------------------------

export function renderIcons(app, tab, host) {
  const size = Math.round(64 * app.settings.finder.iconSize);
  host.style.setProperty("--tile", `${size}px`);
  for (const section of sections(tab.listing)) {
    if (section.title) host.append(h("div", { className: "group-head" }, section.title, h("span", { className: "count", textContent: String(section.items.length) })));
    const grid = h("div", { className: "grid" });
    for (const entry of section.items) {
      const tile = item(app, entry, "tile");
      tile.append(
        h("span", { className: "pic" }, icon(entry, Math.max(64, size * 2), true, "big")),
        h("span", { className: "cap" }, nameOf(app, entry), tagDots(entry)));
      grid.append(tile);
    }
    host.append(grid);
  }
}

// ---- Columns ------------------------------------------------------------------------------------

function inspector(app, entry) {
  const box = h("div", { className: "col inspector" });
  box.append(
    h("span", { className: "pic" }, icon(entry, 256, true, "big")),
    h("div", { className: "i-name", textContent: entry.name }),
    h("div", { className: "i-kind", textContent: `${entry.kind}${entry.isDir ? "" : " – " + fmtSize(entry.size)}` }),
    h("dl", {},
      h("dt", { textContent: "Modified" }), h("dd", { textContent: fmtDate(entry.modified) }),
      h("dt", { textContent: "Created" }), h("dd", { textContent: fmtDate(entry.created) })));
  return box;
}

export function renderColumns(app, tab, host) {
  const wrap = h("div", { className: "cols" });
  tab.cols.forEach((column, index) => {
    const el = h("div", { className: "col" });
    el.dataset.col = String(index);
    if (index === tab.cols.length - 1 && !tab.colPreview) el.classList.add("active");
    if (index === tab.cols.length - 2 && tab.colPreview) el.classList.add("active");
    for (const entry of column.entries) {
      const row = item(app, entry, "crow");
      row.classList.toggle("sel", column.sel === entry.path);
      row.append(...[icon(entry, 32, false), nameOf(app, entry), tagDots(entry), entry.isDir ? h("span", { className: "more" }, glyph("chevron", 10)) : null].filter(Boolean));
      el.append(row);
    }
    wrap.append(el);
  });
  if (tab.colPreview) wrap.append(inspector(app, tab.colPreview));
  host.append(wrap);
  wrap.scrollLeft = wrap.scrollWidth;
}

// ---- Gallery ------------------------------------------------------------------------------------

export function renderGallery(app, tab, host) {
  const entries = tab.listing.entries;
  const focus = entries.find((entry) => entry.path === tab.focus) || entries[0];
  const main = h("div", { className: "gal-main" });
  const strip = h("div", { className: "gal-strip" });
  for (const entry of entries) {
    const thumb = item(app, entry, "gthumb");
    thumb.classList.toggle("sel", focus?.path === entry.path || app.tab.selection.has(entry.path));
    thumb.append(icon(entry, 128, true, "big"), h("span", { className: "name", textContent: shownName(entry, app.settings.finder.showExtensions) }));
    strip.append(thumb);
  }
  host.append(main, strip);
  if (focus) app.fillGallery(main, focus);
  else main.append(h("div", { className: "empty", textContent: "No items" }));
}
