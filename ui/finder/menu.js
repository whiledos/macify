// A macOS-style context menu. Items:
//   { label, shortcut?, action?, disabled?, checked?, sub?: [items] }
//   { separator: true }
//   { dots: [{ id, name, color, on }], onDot(id) }     -- the row of tag colours
import { glyph } from "./icons.js";

const h = (tag, props = {}, ...kids) => {
  const el = Object.assign(document.createElement(tag), props);
  for (const kid of kids.flat()) if (kid != null) el.append(kid);
  return el;
};

let root = null;
let stopListening = null;

// a menu fades and shrinks away instead of vanishing
const leave = (el) => {
  if (!el || el.classList.contains("out")) return;
  el.classList.add("out");
  setTimeout(() => el.remove(), 130);
};

export function closeMenu() {
  const old = root;
  root = null;
  leave(old);
  stopListening?.();
  stopListening = null;
}

export const menuOpen = () => !!root;

function build(items, level, close) {
  const box = h("div", { className: "menu", role: "menu" });
  box.addEventListener("contextmenu", (e) => e.preventDefault());
  // only one flyout of a menu is open at a time: entering another row closes the others
  const closers = [];
  const closeOthers = (own) => closers.forEach((c) => { if (c !== own) c(); });
  for (const item of items) {
    if (item.separator) { box.append(h("div", { className: "mi-sep" })); continue; }
    if (item.dots) {
      const row = h("div", { className: "mi-dots" });
      for (const dot of item.dots) {
        const button = h("button", { className: `dot ${dot.on ? "on" : ""}`, title: dot.name });
        button.style.setProperty("--tag", dot.color);
        button.addEventListener("click", () => { close(); item.onDot(dot.id); });
        row.append(button);
      }
      box.append(row);
      continue;
    }
    const row = h("button", { className: "mi", disabled: !!item.disabled, role: "menuitem" },
      h("span", { className: "tick" }, item.checked ? glyph("check", 12) : null),
      h("span", { className: "text", textContent: item.label }),
      item.sub ? h("span", { className: "arrow" }, glyph("chevron", 11)) : h("span", { className: "key", textContent: item.shortcut || "" }));
    if (item.sub) {
      let flyout = null;
      const openSub = () => {
        closeOthers(closeSub);
        if (flyout) return;
        flyout = build(item.sub, level + 1, close);
        flyout.classList.add("sub");
        document.body.append(flyout);
        const r = row.getBoundingClientRect(), f = flyout.getBoundingClientRect();
        const left = r.right + f.width > innerWidth ? r.left - f.width + 4 : r.right - 4;
        flyout.style.left = `${Math.max(4, left)}px`;
        flyout.style.top = `${Math.min(r.top - 5, innerHeight - f.height - 6)}px`;
        row._flyout = flyout;
        row.classList.add("hot");
      };
      const closeSub = () => { leave(flyout); flyout = null; row.classList.remove("hot"); };
      closers.push(closeSub);
      row.addEventListener("mouseenter", openSub);
      row.addEventListener("click", openSub);
      box.addEventListener("mouseleave", (e) => { if (!(e.relatedTarget instanceof Node) || !flyout?.contains(e.relatedTarget)) closeSub(); });
      box._closeSub = closeSub;
    } else {
      row.addEventListener("mouseenter", () => closeOthers(null));
      row.addEventListener("click", () => { close(); item.action?.(); });
    }
    box.append(row);
  }
  return box;
}

export function showMenu(x, y, items) {
  closeMenu();
  const close = () => closeMenu();
  const box = build(items, 0, close);
  box.style.visibility = "hidden";
  document.body.append(box);
  const r = box.getBoundingClientRect();
  box.style.left = `${Math.max(4, Math.min(x, innerWidth - r.width - 6))}px`;
  box.style.top = `${Math.max(4, Math.min(y, innerHeight - r.height - 6))}px`;
  box.style.visibility = "";
  root = box;
  const away = (e) => { if (!e.target.closest?.(".menu")) close(); };
  const key = (e) => { if (e.key === "Escape") { e.stopPropagation(); close(); } };
  addEventListener("pointerdown", away, true);
  addEventListener("keydown", key, true);
  addEventListener("blur", close);
  addEventListener("resize", close);
  stopListening = () => {
    removeEventListener("pointerdown", away, true);
    removeEventListener("keydown", key, true);
    removeEventListener("blur", close);
    removeEventListener("resize", close);
    document.querySelectorAll(".menu.sub").forEach(leave);
  };
}
