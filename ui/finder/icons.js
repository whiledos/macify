// Icons and thumbnails: asked from the shell through `finder_icon`, cached, and loaded only for
// what is on screen, a few at a time.

const THUMB_EXT = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "heic", "tif", "tiff", "psd", "mp4", "m4v", "mkv", "mov", "avi", "webm", "pdf"]);
// These have an icon of their own; everything else shares one icon per extension.
const OWN_ICON = new Set(["exe", "lnk", "ico", "msi", "url", "scr", "cpl", "appref-ms", ""]);

const cache = new Map();   // key -> data URL | null
const waiting = new Map(); // key -> [callback]
const queue = [];
let running = 0;
const MAX_PARALLEL = 6;
let invoke = null;

export const setInvoke = (fn) => { invoke = fn; };

// The cache key of an entry's image, and how to ask for it.
export function request(entry, size, wantThumb) {
  if (entry.isDir) {
    const own = /^[A-Za-z]:\\?$/.test(entry.path);
    return { key: own ? `drive:${entry.path}` : `dir:${size}`, kind: "icon", size };
  }
  if (wantThumb && THUMB_EXT.has(entry.ext)) {
    return { key: `thumb:${entry.path}:${entry.modified}:${size}`, kind: "any", size };
  }
  const own = OWN_ICON.has(entry.ext);
  return { key: own ? `file:${entry.path}:${size}` : `ext:${entry.ext}:${size}`, kind: "icon", size };
}

function pump() {
  while (running < MAX_PARALLEL && queue.length) {
    const job = queue.shift();
    running++;
    invoke("finder_icon", { path: job.path, size: job.size, kind: job.kind })
      .catch(() => null)
      .then((url) => {
        cache.set(job.key, url ?? null);
        for (const done of waiting.get(job.key) || []) done(url ?? null);
        waiting.delete(job.key);
      })
      .finally(() => { running--; pump(); });
  }
}

function fetchImage(entry, req, done) {
  if (cache.has(req.key)) return done(cache.get(req.key));
  if (waiting.has(req.key)) return waiting.get(req.key).push(done);
  waiting.set(req.key, [done]);
  queue.push({ key: req.key, path: entry.path, size: req.size, kind: req.kind });
  pump();
}

// Fill `img` once it is near the viewport. A thumbnail that does not exist falls back to the icon.
const observer = new IntersectionObserver((hits) => {
  for (const hit of hits) {
    if (!hit.isIntersecting) continue;
    observer.unobserve(hit.target);
    hit.target._load?.();
  }
}, { rootMargin: "200px" });

export function attach(img, entry, size, wantThumb) {
  const req = request(entry, size, wantThumb);
  img._load = () => {
    fetchImage(entry, req, (url) => {
      if (url) { img.src = url; img.classList.add("ready"); return; }
      if (req.kind === "any") {
        const fallback = request(entry, size, false);
        fetchImage(entry, fallback, (icon) => { if (icon) { img.src = icon; img.classList.add("ready"); } });
      }
    });
  };
  if (cache.has(req.key) && cache.get(req.key)) { img.src = cache.get(req.key); img.classList.add("ready"); return; }
  observer.observe(img);
}

export const forget = () => { cache.clear(); };

// Line glyphs for the sidebar and toolbar (24x24, stroke = currentColor).
const G = {
  home: "M4 11l8-7 8 7M6 10v9h12v-9M10 19v-5h4v5",
  desktop: "M3 5h18v11H3zM8 20h8M12 16v4",
  documents: "M6 3h8l4 4v14H6zM14 3v4h4M9 12h6M9 16h6",
  downloads: "M12 4v11M7 11l5 5 5-5M5 20h14",
  pictures: "M3 5h18v14H3zM3 16l5-5 4 4 3-3 6 6M16 9.5a1 1 0 100-.01",
  music: "M9 18V6l10-2v12M9 18a2.5 2.5 0 11-5 0 2.5 2.5 0 015 0zM19 16a2.5 2.5 0 11-5 0 2.5 2.5 0 015 0z",
  videos: "M3 6h13v12H3zM16 10l5-3v10l-5-3",
  drive: "M3 14h18v5H3zM3 14l3-8h12l3 8M17 16.5h.01",
  removable: "M7 3h10v7H7zM9 10v11h6V10M10 6h.01M14 6h.01",
  network: "M12 4a3 3 0 100 .01M5 20a3 3 0 100 .01M19 20a3 3 0 100 .01M12 7v5M12 12l-7 5M12 12l7 5",
  disc: "M12 3a9 9 0 100 18 9 9 0 000-18zM12 10.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3z",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6",
  folder: "M3 6h6l2 2h10v11H3z",
  search: "M10.5 4a6.5 6.5 0 100 13 6.5 6.5 0 000-13zM16 16l5 5",
  back: "M15 5l-7 7 7 7",
  forward: "M9 5l7 7-7 7",
  up: "M5 15l7-7 7 7",
  down: "M5 9l7 7 7-7",
  close: "M6 6l12 12M18 6L6 18",
  plus: "M12 5v14M5 12h14",
  icons: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
  list: "M4 6h16M4 12h16M4 18h16",
  columns: "M3 4h5v16H3zM9.5 4h5v16h-5zM16 4h5v16h-5z",
  gallery: "M3 4h18v10H3zM4 17h4v3H4zM10 17h4v3h-4zM16 17h4v3h-4z",
  chevron: "M9 6l6 6-6 6",
  check: "M5 12l5 5 9-10",
  tag: "M3 12.5V4h8.5l9 9-8.5 8.5zM7.5 8.5h.01",
  compose: "M12 5H5v14h14v-7M18 3l3 3-9 9H9v-3z",
  archive: "M4 5h16v4H4zM5 9v10h14V9M10 13h4",
  folderplus: "M3 6h6l2 2h10v11H3zM12 11v6M9 14h6",
  sidebar: "M3 5h18v14H3zM9 5v14",
  sliders: "M4 7h10M18 7h2M4 17h2M10 17h10M14 4v6M6 14v6",
  trashcan: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6",
  clock: "M12 3.5a8.5 8.5 0 1 0 0 17 8.5 8.5 0 0 0 0-17zM12 7.5V12l3 2",
  ellipsis: "M6 12h.01M12 12h.01M18 12h.01",
  inspector: "M3 5h18v14H3zM15 5v14",
  terminal: "M3 5h18v14H3zM7 10l3 2-3 2M12 15h5",
};

export function glyph(name, size = 16) {
  const span = document.createElement("span");
  span.className = "glyph";
  span.innerHTML = `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="${G[name] || G.folder}"/></svg>`;
  return span;
}
