// Quick Look: Space shows a preview that flies out of the item's icon and back.
import { fmtSize } from "./format.js";
import { glyph } from "./icons.js";

const h = (tag, props = {}, ...kids) => {
  const el = Object.assign(document.createElement(tag), props);
  for (const kid of kids.flat()) if (kid != null) el.append(kid);
  return el;
};

const ANIM = "transform 0.3s cubic-bezier(0.2, 0.9, 0.25, 1), opacity 0.2s ease";

export class QuickLook {
  constructor(invoke) {
    this.invoke = invoke;
    this.root = null;
    this.token = 0;
    this.origin = null;
  }

  get isOpen() { return !!this.root; }

  // `from` is the rectangle of the item's icon on screen (or null).
  async open(entry, from) {
    if (this.root) return this.show(entry, from);
    this.origin = from;
    this.title = h("div", { className: "ql-title" });
    this.body = h("div", { className: "ql-body" });
    this.foot = h("div", { className: "ql-foot" });
    this.panel = h("div", { className: "ql-panel", role: "dialog" },
      h("div", { className: "ql-head" },
        h("button", { className: "ql-close", title: "Close", onclick: () => this.close() }, glyph("close", 12)),
        this.title),
      this.body, this.foot);
    this.root = h("div", { className: "ql" }, this.panel);
    this.root.addEventListener("pointerdown", (e) => { if (e.target === this.root) this.close(); });
    document.body.append(this.root);
    this.fly(true);
    await this.show(entry);
  }

  // From the icon's rectangle to the panel's (or back).
  fly(opening) {
    const panel = this.panel, from = this.origin;
    const to = panel.getBoundingClientRect();
    const away = from
      ? `translate(${from.left + from.width / 2 - (to.left + to.width / 2)}px, ${from.top + from.height / 2 - (to.top + to.height / 2)}px) scale(${Math.max(0.05, Math.min(0.4, from.width / to.width))})`
      : "scale(0.94)";
    panel.style.transition = "none";
    if (opening) {
      panel.style.transform = away;
      panel.style.opacity = "0";
      panel.getBoundingClientRect();
      panel.style.transition = ANIM;
      panel.style.transform = "none";
      panel.style.opacity = "1";
      this.root.classList.add("in");
    } else {
      panel.style.transition = ANIM;
      panel.style.transform = away;
      panel.style.opacity = "0";
      this.root.classList.remove("in");
    }
  }

  async show(entry, from) {
    if (!this.root) return;
    if (from) this.origin = from;
    const mine = ++this.token;
    this.title.textContent = entry.name;
    this.foot.textContent = `${entry.kind}${entry.isDir ? "" : " · " + fmtSize(entry.size)}`;
    this.body.replaceChildren(h("div", { className: "ql-wait", textContent: "…" }));
    let preview;
    try { preview = await this.invoke("finder_preview", { path: entry.path }); } catch (_) { preview = { kind: "icon", url: null, summary: "" }; }
    if (mine !== this.token || !this.root) return;
    if (entry.isDir && preview.summary) this.foot.textContent = `Folder · ${preview.summary}`;
    this.body.replaceChildren(...this.content(preview, entry).filter(Boolean));
  }

  content(preview, entry) {
    if (preview.kind === "text") {
      return [h("pre", { className: "ql-text", textContent: preview.text }), preview.truncated ? h("div", { className: "ql-more", textContent: "The rest of the file is not shown" }) : null];
    }
    if (preview.kind === "image" && preview.url) return [h("img", { className: "ql-image", src: preview.url, alt: entry.name, draggable: false })];
    return [preview.url ? h("img", { className: "ql-icon", src: preview.url, alt: "", draggable: false }) : h("div", { className: "ql-wait", textContent: entry.name })];
  }

  close() {
    if (!this.root) return;
    const root = this.root;
    this.token++;
    this.fly(false);
    this.root = null;
    setTimeout(() => root.remove(), 260);
  }
}
