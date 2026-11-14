// Development stand-in for the finder_* commands: an in-memory file tree, so the Finder page runs
// in a plain browser (see ui-dev-server.mjs). Not shipped.
(() => {
  const mock = window.__TAURI_MOCK__;
  if (!mock) return;
  const now = Math.floor(Date.now() / 1000);
  const DAY = 86400;
  const HOME = "C:\\Users\\me";

  const f = (name, size, days = 0, text) => ({ name, size, modified: now - days * DAY - 3600 * 3, text });
  const d = (name, children = [], days = 0) => ({ name, dir: true, children, modified: now - days * DAY - 3600 * 5 });
  const root = {
    "C:\\": d("C:", [
      d("Users", [d("me", [
        d("Desktop", [f("notes.txt", 1200, 1, "Buy milk\nCall the bank\nFinish the Finder\n"), f("screenshot.png", 482_113, 0), d("Project X", [f("plan.md", 5400, 3, "# Plan\n\n- ship it\n")], 2)]),
        d("Documents", [
          d("Invoices", [f("invoice-001.pdf", 91_000, 40), f("invoice-002.pdf", 88_000, 20), f("invoice-010.pdf", 95_000, 2)], 2),
          d("Reports", [f("q3.xlsx", 245_000, 55), f("q4.xlsx", 301_000, 6)], 6),
          f("CV.docx", 64_300, 120), f("budget.csv", 12_300, 14, "month,amount\njan,100\nfeb,120\n"), f("todo.txt", 220, 0, "1. test the Finder\n2. commit\n"),
        ], 1),
        d("Downloads", [f("setup.exe", 84_000_000, 9), f("archive.zip", 5_300_000, 30), f("photo.jpg", 2_400_000, 1), f("song.mp3", 7_800_000, 70), f("movie.mp4", 1_450_000_000, 200)], 0),
        d("Pictures", [f("beach.jpg", 3_100_000, 12), f("cat.png", 820_000, 3), f("logo.svg", 4_100, 30), d("Vacation", [f("IMG_0001.jpg", 2_000_000, 90), f("IMG_0002.jpg", 2_100_000, 90)], 90)], 3),
        d("Music", [f("track01.mp3", 5_000_000, 300)], 300), d("Videos", [], 400),
        f("readme.txt", 90, 5, "Hello from the mock file system.\n"), f(".hidden-config", 30, 1, "x=1\n"),
      ], 0)]),
      d("Windows", [f("notepad.exe", 360_000, 500)]), d("Program Files", []),
    ]),
    "D:\\": d("D:", [d("Backups", []), f("data.bin", 700_000_000, 20)]),
  };
  const nodeAt = (path) => {
    const parts = path.split("\\").filter(Boolean);
    if (!parts.length) return null;
    let node = root[parts[0].toUpperCase() + "\\"];
    for (const part of parts.slice(1)) node = node?.children?.find((c) => c.name.toLowerCase() === part.toLowerCase());
    return node ?? null;
  };
  const join = (dir, name) => (dir.endsWith("\\") ? dir + name : `${dir}\\${name}`);
  const parentOf = (p) => p.replace(/\\[^\\]*$/, "") || p;
  const KIND = { png: "PNG image", jpg: "JPEG image", svg: "SVG image", txt: "Plain text", md: "Markdown document", pdf: "PDF document", docx: "Word document", xlsx: "Excel spreadsheet", csv: "CSV document", exe: "Application", zip: "ZIP archive", mp3: "MP3 audio", mp4: "MPEG-4 movie", bin: "Document" };
  const tagStore = new Map();
  const clip = { items: [], cut: false };

  const entryOf = (path, node) => {
    const ext = node.dir ? "" : (node.name.includes(".") && node.name.lastIndexOf(".") > 0 ? node.name.split(".").pop().toLowerCase() : "");
    return { name: node.dir && /^[A-Z]:$/.test(node.name) ? node.name + "\\" : node.name, path, isDir: !!node.dir, isLink: false, hidden: node.name.startsWith("."), ext,
      size: node.dir ? 0 : node.size, modified: node.modified, created: node.modified - 86400 * 3, kind: node.dir ? "Folder" : KIND[ext] || (ext ? `${ext.toUpperCase()} document` : "Document"), tags: tagStore.get(path.toLowerCase()) || [] };
  };
  const nat = (a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });
  const sortEntries = (entries, order) => {
    entries.sort((a, b) => {
      if (order.foldersFirst && order.key === "name" && a.isDir !== b.isDir) return a.isDir ? -1 : 1;
      const by = { name: nat(a.name, b.name), kind: a.kind.localeCompare(b.kind) || nat(a.name, b.name), modified: a.modified - b.modified, created: a.created - b.created, size: a.size - b.size }[order.key];
      return order.ascending ? by : -by;
    });
  };
  const bucket = (e, by, nowS) => {
    if (by === "kind") return [e.isDir ? 0 : 1, e.kind];
    if (by === "name") return [1, e.name[0].toUpperCase()];
    if (by === "size") { const s = e.size; return e.isDir ? [-1, "Folders"] : s < 1e5 ? [0, "0 – 100 KB"] : s < 1e7 ? [1, "100 KB – 10 MB"] : [2, "Over 10 MB"]; }
    const days = Math.floor((nowS - e[by]) / 86400);
    return days <= 0 ? [0, "Today"] : days === 1 ? [1, "Yesterday"] : days <= 7 ? [2, "Previous 7 Days"] : days <= 30 ? [3, "Previous 30 Days"] : [4, "Earlier"];
  };
  const arrange = (entries, { order, groupBy, now: nowS }) => {
    sortEntries(entries, order);
    const groups = [];
    if (groupBy && groupBy !== "none") {
      const keyed = entries.map((e) => [bucket(e, groupBy, nowS), e]);
      keyed.sort((a, b) => a[0][0] - b[0][0] || a[0][1].localeCompare(b[0][1]));
      entries.splice(0, entries.length, ...keyed.map(([, e]) => e));
      keyed.forEach(([[, title]], i) => { const last = groups.at(-1); if (last?.title === title) last.len++; else groups.push({ title, start: i, len: 1 }); });
    }
    return groups;
  };
  const listing = (path, entries, args) => {
    const groups = arrange(entries, args);
    return { path, parent: path === "" ? null : /^[A-Z]:\\?$/.test(path) ? "" : parentOf(path), crumbs: [], entries, groups, free: path ? 214_000_000_000 : null };
  };

  const icon = (kind, label) => {
    const colors = { folder: ["#5ac8fa", "#2f9edb"], file: ["#f4f5f7", "#c7ccd3"], drive: ["#c7ccd3", "#8b929c"] };
    const [a, b] = colors[kind] || colors.file;
    const body = kind === "folder"
      ? `<path d="M6 20h40l8 10h52a6 6 0 016 6v62a6 6 0 01-6 6H12a6 6 0 01-6-6z" fill="${b}"/><rect x="6" y="38" width="116" height="62" rx="7" fill="${a}"/>`
      : kind === "drive"
        ? `<rect x="10" y="40" width="108" height="50" rx="9" fill="${a}"/><rect x="10" y="74" width="108" height="16" rx="6" fill="${b}"/><circle cx="102" cy="82" r="3" fill="#59d97a"/>`
        : `<path d="M30 8h50l24 24v88H30z" fill="${a}" stroke="${b}" stroke-width="3"/><path d="M80 8v24h24" fill="${b}"/><text x="67" y="92" font-family="Segoe UI,sans-serif" font-size="22" font-weight="700" text-anchor="middle" fill="#6b7280">${(label || "").slice(0, 4).toUpperCase()}</text>`;
    return "data:image/svg+xml;utf8," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">${body}</svg>`);
  };
  const photo = (seed) => {
    const hue = [...seed].reduce((s, c) => s + c.charCodeAt(0), 0) % 360;
    return "data:image/svg+xml;utf8," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 220"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="hsl(${hue},70%,62%)"/><stop offset="1" stop-color="hsl(${(hue + 70) % 360},65%,38%)"/></linearGradient></defs><rect width="320" height="220" fill="url(#g)"/><circle cx="240" cy="62" r="26" fill="rgba(255,255,255,.55)"/><path d="M0 220V150l80-50 70 55 60-40 110 70v35z" fill="rgba(0,0,0,.28)"/></svg>`);
  };
  const isImage = (e) => ["png", "jpg", "jpeg", "svg", "gif"].includes(e.ext);

  const mutate = (path, fn) => { const parent = nodeAt(parentOf(path)); if (!parent?.children) throw "cannot be found"; fn(parent, parent.children.findIndex((c) => c.name.toLowerCase() === path.split("\\").pop().toLowerCase())); };
  const unique = (dir, name, suffix) => {
    const taken = (n) => dir.children.some((c) => c.name.toLowerCase() === n.toLowerCase());
    if (!taken(name)) return name;
    const dot = name.lastIndexOf("."), stem = dot > 0 ? name.slice(0, dot) : name, ext = dot > 0 ? name.slice(dot) : "";
    for (let n = suffix ? 1 : 2; ; n++) { const candidate = suffix ? `${stem} ${suffix}${n > 1 ? " " + n : ""}${ext}` : `${stem} ${n}${ext}`; if (!taken(candidate)) return candidate; }
  };
  const searchTree = (path, words, out) => {
    for (const child of nodeAt(path)?.children ?? []) {
      const p = join(path, child.name);
      if (words.every((w) => child.name.toLowerCase().includes(w))) out.push(entryOf(p, child));
      if (child.dir) searchTree(p, words, out);
    }
  };

  Object.assign(mock.handlers, {
    finder_start: () => HOME,
    finder_places: () => ({
      favorites: ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"].map((n) => ({ id: n.toLowerCase(), name: n, path: join(HOME, n), icon: n.toLowerCase() })).concat([]).reduce((acc, p) => acc.concat(p), [{ id: "home", name: "me", path: HOME, icon: "home" }]),
      locations: [
        { id: "drive-C", name: "Local Disk (C:)", path: "C:\\", icon: "drive", free: 214_000_000_000, total: 512_000_000_000 },
        { id: "drive-D", name: "Data (D:)", path: "D:\\", icon: "drive", free: 780_000_000_000, total: 1_000_000_000_000 },
        { id: "trash", name: "Trash", path: "shell:RecycleBinFolder", icon: "trash" },
      ],
    }),
    finder_tags: () => ["red", "orange", "yellow", "green", "blue", "purple", "gray"].map((id) => ({ id, name: id[0].toUpperCase() + id.slice(1) })),
    finder_list: (args) => {
      if (args.path === "") {
        const drives = [["C:", 512e9], ["D:", 1e12]].map(([n, size]) => ({ ...entryOf(n + "\\", { name: n, dir: true, modified: 0 }), kind: "Local Disk", size, name: n === "C:" ? "Local Disk (C:)" : "Data (D:)" }));
        return listing("", drives, args);
      }
      const node = nodeAt(args.path);
      if (!node) return Promise.reject(`\u201c${args.path}\u201d cannot be found`);
      if (!node.dir) return Promise.reject("not a folder");
      const showHidden = mock.settings().finder?.showHidden;
      const entries = node.children.map((c) => entryOf(join(args.path, c.name), c)).filter((e) => showHidden || !e.hidden);
      return listing(args.path, entries, args);
    },
    finder_tagged: (args) => {
      const entries = [];
      for (const [p, tags] of tagStore) if (tags.includes(args.tag)) { const n = nodeAt(p); if (n) entries.push(entryOf(Object.keys({ [p]: 1 })[0], n)); }
      return { path: "", parent: null, crumbs: [], entries, groups: arrange(entries, args), free: null };
    },
    finder_search: ({ root: dir, text, order, now: nowS }) => {
      const out = [];
      searchTree(dir, text.toLowerCase().split(/\s+/).filter(Boolean), out);
      const groups = arrange(out, { order, groupBy: "none", now: nowS });
      return { entries: out, groups, complete: true, cancelled: false };
    },
    finder_search_cancel: () => null,
    finder_icon: ({ path, kind }) => {
      const node = nodeAt(path);
      const e = node ? entryOf(path, node) : null;
      if (!e) return null;
      if (/^[A-Z]:\\$/.test(path)) return icon("drive");
      if (e.isDir) return icon("folder");
      if (kind === "any" && isImage(e)) return photo(e.name);
      return icon("file", e.ext);
    },
    finder_preview: ({ path }) => {
      const node = nodeAt(path), e = node && entryOf(path, node);
      if (!e) return { kind: "icon", url: null, summary: "" };
      if (e.isDir) return { kind: "folder", url: icon("folder"), summary: `${node.children.length} items`, truncated: false };
      if (isImage(e)) return { kind: "image", url: photo(e.name), summary: "", truncated: false };
      if (node.text) return { kind: "text", text: node.text, truncated: false, summary: "" };
      return { kind: "icon", url: icon("file", e.ext), summary: "", truncated: false };
    },
    finder_info: ({ path }) => {
      const node = nodeAt(path), e = entryOf(path, node);
      return { entry: e, location: parentOf(path), sizeText: e.isDir ? "4.2 MB (4,200,000 bytes) for 12 files" : `${e.size.toLocaleString()} bytes`, items: e.isDir ? node.children.length : null, accessed: e.modified, readOnly: false, complete: true };
    },
    finder_open: ({ path }) => { window.__opened = path; },
    finder_reveal: ({ path }) => { window.__revealed = path; },
    finder_open_window: () => { window.__newWindow = true; },
    finder_rename: ({ path, name }) => {
      if (/[\\/:*?"<>|]/.test(name)) return Promise.reject("The name cannot contain \u201c?\u201d");
      let result = path;
      mutate(path, (parent, at) => {
        if (parent.children.some((c, i) => i !== at && c.name.toLowerCase() === name.toLowerCase())) throw `A file named \u201c${name}\u201d already exists here`;
        parent.children[at].name = name;
        result = join(parentOf(path), name);
      });
      return result;
    },
    finder_new_folder: ({ dir }) => { const n = nodeAt(dir); const name = unique(n, "untitled folder"); n.children.push(d(name, [], 0)); return join(dir, name); },
    finder_duplicate: ({ items }) => items.map((p) => { const parent = nodeAt(parentOf(p)), node = nodeAt(p); const name = unique(parent, node.name, "copy"); parent.children.push({ ...structuredClone(node), name }); return join(parentOf(p), name); }),
    finder_copy: ({ items, dir }) => items.map((p) => { const target = nodeAt(dir), node = nodeAt(p); const name = unique(target, node.name, parentOf(p).toLowerCase() === dir.toLowerCase() ? "copy" : ""); target.children.push({ ...structuredClone(node), name }); return join(dir, name); }),
    finder_move: ({ items, dir }) => items.map((p) => { const target = nodeAt(dir); let node; mutate(p, (parent, at) => { node = parent.children.splice(at, 1)[0]; }); target.children.push(node); return join(dir, node.name); }),
    finder_trash: ({ items }) => { items.forEach((p) => mutate(p, (parent, at) => parent.children.splice(at, 1))); return null; },
    finder_undo: () => Promise.reject("Nothing to undo"),
    finder_undo_label: () => null,
    finder_tag: ({ items, tag }) => {
      const first = (tagStore.get(items[0].toLowerCase()) || []).includes(tag);
      for (const p of items) { const have = tagStore.get(p.toLowerCase()) || []; const next = first ? have.filter((t) => t !== tag) : have.includes(tag) ? have : [...have, tag]; if (next.length) tagStore.set(p.toLowerCase(), next); else tagStore.delete(p.toLowerCase()); }
      return !first;
    },
    finder_clipboard_set: ({ items, cut }) => { clip.items = items; clip.cut = cut; return null; },
    finder_clipboard_get: () => (clip.items.length ? { items: clip.items, cut: clip.cut } : null),
    finder_shell_menu: ({ items }) => { window.__shellMenu = items; },
  });
  // some entries start tagged so the dots show
  tagStore.set(`${HOME}\\Documents\\todo.txt`.toLowerCase(), ["red", "orange"]);
  tagStore.set(`${HOME}\\Desktop\\Project X`.toLowerCase(), ["blue"]);
  tagStore.set(`${HOME}\\Pictures\\cat.png`.toLowerCase(), ["green"]);
})();
